#include "script.h"

#include <cmath>
#include <cstdio>
#include <cstring>
#include <memory>
#include <string>
#include <vector>

#include "include/libplatform/libplatform.h"
#include "include/v8.h"

using v8::Array;
using v8::ArrayBuffer;
using v8::ArrayBufferView;
using v8::Context;
using v8::Float64Array;
using v8::Function;
using v8::FunctionCallbackInfo;
using v8::Global;
using v8::HandleScope;
using v8::HeapStatistics;
using v8::Int32;
using v8::Integer;
using v8::Isolate;
using v8::Local;
using v8::NewStringType;
using v8::Number;
using v8::Object;
using v8::PromiseRejectMessage;
using v8::ScriptCompiler;
using v8::ScriptOrigin;
using v8::String;
using v8::TryCatch;
using v8::Uint8Array;
using v8::Undefined;
using v8::UnboundScript;
using v8::V8;
using v8::Value;

struct Kept {
  Global<UnboundScript> script;
  std::string cache;
};

struct Script {
  std::unique_ptr<ArrayBuffer::Allocator> allocator;
  Isolate *isolate;
  Global<Context> context;
  Global<Object> host;
  double *numbers;
  std::vector<Kept> kept;
  std::vector<Global<v8::Promise>> rejected;
  void (*log)(const char *);
};

struct Call {
  const FunctionCallbackInfo<Value> *info;
  Isolate *isolate;
  std::string text[6];
};

namespace {

std::unique_ptr<v8::Platform> platform;
void (*handler)(Call *, int);

Local<String> text_of(Isolate *isolate, const char *text, size_t size) {
  return String::NewFromUtf8(isolate, text, NewStringType::kNormal, (int)size).ToLocalChecked();
}

Local<String> name_of(Isolate *isolate, const char *name) {
  return String::NewFromUtf8(isolate, name, NewStringType::kInternalized).ToLocalChecked();
}

Local<Uint8Array> bytes_of(Isolate *isolate, const char *bytes, size_t size) {
  auto buffer = ArrayBuffer::New(isolate, size);
  if (size) memcpy(buffer->Data(), bytes, size);
  return Uint8Array::New(buffer, 0, size);
}

void report(Script *script, TryCatch &caught, Local<Context> context, const char *where) {
  if (!caught.HasCaught()) return;
  Local<Value> stack;
  String::Utf8Value text(script->isolate,
                         caught.StackTrace(context).ToLocal(&stack) ? stack : caught.Exception());
  script->log((std::string(where) + ": " + (*text ? *text : "unknown")).c_str());
}

// A promise can reject before even the await around it has attached its handler.
void rejected(PromiseRejectMessage message) {
  if (message.GetEvent() != v8::kPromiseRejectWithNoHandler) return;
  auto *isolate = Isolate::GetCurrent();
  auto *script = static_cast<Script *>(isolate->GetData(0));
  script->rejected.emplace_back(isolate, message.GetPromise());
}

// Once the microtasks have run, tell the page only about promises still unhandled.
void report_rejections(Isolate *isolate, void *data) {
  auto *script = static_cast<Script *>(data);
  if (script->rejected.empty()) return;
  // A listener can reject another promise. Leave that for the next checkpoint.
  std::vector<Global<v8::Promise>> pending;
  pending.swap(script->rejected);
  HandleScope handles(isolate);
  auto context = script->context.Get(isolate);
  for (auto &entry : pending) {
    auto promise = entry.Get(isolate);
    if (promise->HasHandler()) continue;
    TryCatch caught(isolate);
    Local<Value> f;
    if (context->Global()->Get(context, name_of(isolate, "hostRejected")).ToLocal(&f) &&
        f->IsFunction()) {
      Local<Value> args[] = {promise, promise->Result()};
      (void)f.As<Function>()->Call(context, Undefined(isolate), 2, args);
    }
    report(script, caught, context, "hostRejected");
  }
}

ScriptCompiler::CachedData *read_cache(const char *path) {
  FILE *f = fopen(path, "rb");
  if (!f) return nullptr;
  fseek(f, 0, SEEK_END);
  long size = ftell(f);
  rewind(f);
  auto *data = new uint8_t[size];
  bool whole = fread(data, 1, size, f) == (size_t)size;
  fclose(f);
  if (whole) return new ScriptCompiler::CachedData(data, (int)size, ScriptCompiler::CachedData::BufferOwned);
  delete[] data;
  return nullptr;
}

}  // namespace

Script *script_new(const char *flags, void (*log)(const char *)) {
  if (!platform) {
    V8::SetFlagsFromString(flags);
    platform = v8::platform::NewDefaultPlatform(2);
    V8::InitializePlatform(platform.get());
    V8::Initialize();
  }
  std::unique_ptr<ArrayBuffer::Allocator> allocator(ArrayBuffer::Allocator::NewDefaultAllocator());
  Isolate::CreateParams params;
  params.array_buffer_allocator = allocator.get();
  auto *script = new Script{std::move(allocator), Isolate::New(params)};
  script->log = log;
  Isolate *isolate = script->isolate;
  isolate->Enter();
  HandleScope handles(isolate);
  auto context = Context::New(isolate);
  script->context.Reset(isolate, context);
  context->Enter();
  auto host = Object::New(isolate);
  auto buffer = ArrayBuffer::New(isolate, 16 * sizeof(double));
  script->numbers = static_cast<double *>(buffer->Data());
  host->Set(context, name_of(isolate, "numbers"), Float64Array::New(buffer, 0, 16)).Check();
  context->Global()->Set(context, name_of(isolate, "host"), host).Check();
  script->host.Reset(isolate, host);
  isolate->SetData(0, script);
  isolate->SetPromiseRejectCallback(rejected);
  isolate->AddMicrotasksCompletedCallback(report_rejections, script);
  return script;
}

void script_free(Script *script) {
  Isolate *isolate = script->isolate;
  isolate->RemoveMicrotasksCompletedCallback(report_rejections, script);
  script->rejected.clear();
  {
    HandleScope handles(isolate);
    script->context.Get(isolate)->Exit();
  }
  script->kept.clear();
  script->host.Reset();
  script->context.Reset();
  isolate->Exit();
  isolate->Dispose();
  delete script;
}

const char *script_version() { return V8::GetVersion(); }

void script_handle(void (*f)(Call *, int)) { handler = f; }

void script_define(Script *script, const char *name, int op) {
  Isolate *isolate = script->isolate;
  HandleScope handles(isolate);
  auto context = script->context.Get(isolate);
  auto forward = [](const FunctionCallbackInfo<Value> &info) {
    Call call{&info, info.GetIsolate()};
    handler(&call, info.DataV2().As<Value>().As<Int32>()->Value());
  };
  auto f = Function::New(context, forward, Integer::New(isolate, op)).ToLocalChecked();
  script->host.Get(isolate)->Set(context, name_of(isolate, name), f).Check();
}

double *script_numbers(Script *script) { return script->numbers; }

bool script_run(Script *script, const char *name, const char *code, size_t size, const char *cache) {
  Isolate *isolate = script->isolate;
  HandleScope handles(isolate);
  auto context = script->context.Get(isolate);
  TryCatch caught(isolate);
  auto *cached = cache ? read_cache(cache) : nullptr;
  ScriptOrigin origin(name_of(isolate, name));
  ScriptCompiler::Source source(text_of(isolate, code, size), origin, cached);
  auto how = cached ? ScriptCompiler::kConsumeCodeCache : ScriptCompiler::kNoCompileOptions;
  Local<UnboundScript> compiled;
  if (!ScriptCompiler::CompileUnboundScript(isolate, &source, how).ToLocal(&compiled)) {
    report(script, caught, context, name);
    return false;
  }
  if (cache && (!cached || cached->rejected)) script->kept.push_back({{isolate, compiled}, cache});
  if (compiled->BindToCurrentContext()->Run(context).IsEmpty()) {
    report(script, caught, context, name);
    return false;
  }
  return true;
}

void script_keep(Script *script) {
  HandleScope handles(script->isolate);
  for (auto &kept : script->kept) {
    auto compiled = kept.script.Get(script->isolate);
    std::unique_ptr<ScriptCompiler::CachedData> data(ScriptCompiler::CreateCodeCache(compiled));
    FILE *f = data ? fopen(kept.cache.c_str(), "wb") : nullptr;
    if (!f) continue;
    fwrite(data->data, 1, data->length, f);
    fclose(f);
  }
  script->kept.clear();
}

double script_call(Script *script, const char *function, const Arg *args, int count) {
  Isolate *isolate = script->isolate;
  HandleScope handles(isolate);
  auto context = script->context.Get(isolate);
  auto f = context->Global()->Get(context, name_of(isolate, function)).ToLocalChecked();
  if (!f->IsFunction()) return NAN;
  std::vector<Local<Value>> given;
  for (const Arg *arg = args; arg < args + count; arg++) {
    switch (arg->kind) {
      case ARG_NUMBER: given.push_back(Number::New(isolate, arg->number)); break;
      case ARG_TEXT: given.push_back(text_of(isolate, arg->data, arg->size)); break;
      default: given.push_back(bytes_of(isolate, arg->data, arg->size));
    }
  }
  TryCatch caught(isolate);
  Local<Value> answer;
  if (!f.As<Function>()->Call(context, Undefined(isolate), count, given.data()).ToLocal(&answer)) {
    report(script, caught, context, function);
    return NAN;
  }
  return answer->IsNumber() ? answer.As<Number>()->Value() : NAN;
}

void script_idle(Script *script) {
  while (v8::platform::PumpMessageLoop(platform.get(), script->isolate)) {
  }
}

void script_heap(Script *script, double out[3]) {
  HeapStatistics heap;
  script->isolate->GetHeapStatistics(&heap);
  out[0] = heap.used_heap_size() / 1048576.0;
  out[1] = heap.total_physical_size() / 1048576.0;
  out[2] = heap.external_memory() / 1048576.0;
}

double call_number(Call *call, int at) {
  return (*call->info)[at]->NumberValue(call->isolate->GetCurrentContext()).FromMaybe(NAN);
}

bool call_has(Call *call, int at) { return !(*call->info)[at]->IsNullOrUndefined(); }

const char *call_text(Call *call, int at, size_t *size) {
  Local<String> value;
  auto &text = call->text[at];
  if ((*call->info)[at]->ToString(call->isolate->GetCurrentContext()).ToLocal(&value)) {
    text.resize(value->Utf8Length(call->isolate));
    value->WriteUtf8(call->isolate, text.data(), text.size(), String::WriteFlags::kReplaceInvalidUtf8);
  }
  *size = text.size();
  return text.data();
}

const char *call_bytes(Call *call, int at, size_t *size) {
  auto value = (*call->info)[at];
  *size = 0;
  if (!value->IsArrayBufferView()) return nullptr;
  auto view = value.As<ArrayBufferView>();
  *size = view->ByteLength();
  return static_cast<char *>(view->GetBuffer()->Data()) + view->ByteOffset();
}

void call_give_number(Call *call, double value) { call->info->GetReturnValue().Set(value); }

void call_give_bool(Call *call, bool value) { call->info->GetReturnValue().Set(value); }

void call_give_text(Call *call, const char *text, size_t size) {
  call->info->GetReturnValue().Set(text_of(call->isolate, text, size));
}

void call_give_numbers(Call *call, const double *values, size_t count) {
  std::vector<Local<Value>> all;
  for (size_t i = 0; i < count; i++) all.push_back(Number::New(call->isolate, values[i]));
  call->info->GetReturnValue().Set(Array::New(call->isolate, all.data(), count));
}

void call_give_bytes(Call *call, const char *bytes, size_t size) {
  call->info->GetReturnValue().Set(bytes_of(call->isolate, bytes, size));
}
