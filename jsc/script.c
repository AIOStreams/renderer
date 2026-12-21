#include "script.h"

#include <CoreFoundation/CoreFoundation.h>
#include <JavaScriptCore/JavaScriptCore.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define NUMBERS 16
#define TEXTS 6
#define SHORT_TEXT 128

struct Script {
  JSGlobalContextRef context;
  JSObjectRef host;
  double numbers[NUMBERS];
  void (*log)(const char *);
};

struct Call {
  JSContextRef context;
  const JSValueRef *args;
  int count;
  JSValueRef answer;
  char *text[TEXTS];
  char short_text[TEXTS][SHORT_TEXT];
};

// Not in the SDK's headers.
extern void JSGlobalContextSetUnhandledRejectionCallback(JSGlobalContextRef, JSObjectRef, JSValueRef *)
    __attribute__((weak_import));

static void (*handler)(Call *, int);
static JSClassRef forwarder;

static JSStringRef text_of(const char *text, size_t size) {
  if (!memchr(text, 0, size)) {
    char few[256];
    char *ended = size < sizeof few ? few : malloc(size + 1);
    memcpy(ended, text, size);
    ended[size] = 0;
    JSStringRef string = JSStringCreateWithUTF8CString(ended);
    if (ended != few) free(ended);
    return string;
  }
  CFStringRef whole = CFStringCreateWithBytes(NULL, (const UInt8 *)text, (CFIndex)size, kCFStringEncodingUTF8, false);
  JSStringRef string = whole ? JSStringCreateWithCFString(whole) : JSStringCreateWithUTF8CString("");
  if (whole) CFRelease(whole);
  return string;
}

static JSValueRef value_of_text(JSContextRef context, const char *text, size_t size) {
  JSStringRef string = text_of(text ? text : "", text ? size : 0);
  JSValueRef value = JSValueMakeString(context, string);
  JSStringRelease(string);
  return value;
}

static JSValueRef value_of_bytes(JSContextRef context, const char *bytes, size_t size) {
  JSObjectRef array = JSObjectMakeTypedArray(context, kJSTypedArrayTypeUint8Array, size, NULL);
  if (array && size) memcpy(JSObjectGetTypedArrayBytesPtr(context, array, NULL), bytes, size);
  return array ? array : JSValueMakeUndefined(context);
}

static JSValueRef property(JSContextRef context, JSObjectRef object, const char *name) {
  JSStringRef string = JSStringCreateWithUTF8CString(name);
  JSValueRef value = JSObjectGetProperty(context, object, string, NULL);
  JSStringRelease(string);
  return value;
}

static void set_property(JSContextRef context, JSObjectRef object, const char *name, JSValueRef value) {
  JSStringRef string = JSStringCreateWithUTF8CString(name);
  JSObjectSetProperty(context, object, string, value, kJSPropertyAttributeNone, NULL);
  JSStringRelease(string);
}

static char *copy_text(JSContextRef context, JSValueRef value) {
  JSStringRef string = JSValueToStringCopy(context, value, NULL);
  if (!string) return strdup("unknown");
  size_t room = JSStringGetMaximumUTF8CStringSize(string);
  char *text = malloc(room);
  JSStringGetUTF8CString(string, text, room);
  JSStringRelease(string);
  return text;
}

static void report(Script *script, JSValueRef thrown, const char *where) {
  if (!thrown) return;
  JSContextRef context = script->context;
  char *what = copy_text(context, thrown);
  char *stack = NULL;
  if (JSValueIsObject(context, thrown)) {
    JSValueRef value = property(context, (JSObjectRef)thrown, "stack");
    if (value && JSValueIsString(context, value)) stack = copy_text(context, value);
  }
  char *line = NULL;
  asprintf(&line, "%s: %s%s%s", where, what, stack ? "\n" : "", stack ? stack : "");
  script->log(line);
  free(line);
  free(stack);
  free(what);
}

static JSValueRef forward(JSContextRef context, JSObjectRef function, JSObjectRef self, size_t count,
                          const JSValueRef args[], JSValueRef *thrown) {
  (void)self, (void)thrown;
  Call call;
  call.context = context;
  call.args = args;
  call.count = (int)count;
  call.answer = JSValueMakeUndefined(context);
  memset(call.text, 0, sizeof call.text);
  handler(&call, (int)(intptr_t)JSObjectGetPrivate(function));
  for (int i = 0; i < TEXTS; i++)
    if (call.text[i] != call.short_text[i]) free(call.text[i]);
  return call.answer;
}

static JSValueRef argument(Call *call, int at) {
  return at < call->count ? call->args[at] : JSValueMakeUndefined(call->context);
}

static bool run(Script *script, const char *name, JSStringRef code, JSValueRef *answer) {
  JSStringRef string = JSStringCreateWithUTF8CString(name);
  JSValueRef thrown = NULL;
  JSValueRef value = JSEvaluateScript(script->context, code, NULL, string, 1, &thrown);
  JSStringRelease(string);
  report(script, thrown, name);
  if (answer) *answer = value;
  return !thrown;
}

Script *script_new(const char *flags, void (*log)(const char *)) {
  if (!forwarder) {
    JSClassDefinition definition = kJSClassDefinitionEmpty;
    definition.className = "Function";
    definition.callAsFunction = forward;
    forwarder = JSClassCreate(&definition);
  }
  Script *script = calloc(1, sizeof *script);
  script->log = log;
  JSGlobalContextRef context = script->context = JSGlobalContextCreate(NULL);
  if (!context) {
    log("no JavaScriptCore context");
    free(script);
    return NULL;
  }
  JSGlobalContextSetInspectable(context, strstr(flags, "--inspectable") != NULL);
  script->host = JSObjectMake(context, NULL, NULL);
  JSObjectRef global = JSContextGetGlobalObject(context);
  set_property(context, global, "host", script->host);
  JSObjectRef numbers = JSObjectMakeTypedArrayWithBytesNoCopy(
      context, kJSTypedArrayTypeFloat64Array, script->numbers, sizeof script->numbers, NULL, NULL, NULL);
  set_property(context, script->host, "numbers", numbers);
  if (JSGlobalContextSetUnhandledRejectionCallback) {
    JSStringRef code = JSStringCreateWithUTF8CString("(promise, value) => globalThis.hostRejected?.(promise, value)");
    JSValueRef tell = NULL;
    if (run(script, "rejections", code, &tell) && tell)
      JSGlobalContextSetUnhandledRejectionCallback(context, (JSObjectRef)tell, NULL);
    JSStringRelease(code);
  }
  return script;
}

void script_free(Script *script) {
  // The context's array may still look at the numbers until it is gone.
  JSGlobalContextRelease(script->context);
  free(script);
}

const char *script_version(void) { return "JavaScriptCore"; }

void script_handle(void (*f)(Call *, int)) { handler = f; }

void script_define(Script *script, const char *name, int op) {
  set_property(script->context, script->host, name, JSObjectMake(script->context, forwarder, (void *)(intptr_t)op));
}

double *script_numbers(Script *script) { return script->numbers; }

bool script_run(Script *script, const char *name, const char *code, size_t size, const char *cache) {
  (void)cache;  // Only Apple's own code can keep what it compiled.
  JSStringRef string = text_of(code, size);
  bool is_done = run(script, name, string, NULL);
  JSStringRelease(string);
  return is_done;
}

void script_keep(Script *script) { (void)script; }

double script_call(Script *script, const char *function, const Arg *args, int count) {
  JSContextRef context = script->context;
  JSValueRef found = property(context, JSContextGetGlobalObject(context), function);
  if (!found || !JSValueIsObject(context, found)) return NAN;
  // On the stack, where the collector looks for values.
  JSValueRef given[count > 0 ? count : 1];
  for (int i = 0; i < count; i++) {
    switch (args[i].kind) {
      case ARG_NUMBER: given[i] = JSValueMakeNumber(context, args[i].number); break;
      case ARG_TEXT: given[i] = value_of_text(context, args[i].data, args[i].size); break;
      default: given[i] = value_of_bytes(context, args[i].data, args[i].size);
    }
  }
  JSValueRef thrown = NULL;
  JSValueRef answer = JSObjectCallAsFunction(context, (JSObjectRef)found, NULL, (size_t)count, given, &thrown);
  report(script, thrown, function);
  return answer && !thrown && JSValueIsNumber(context, answer) ? JSValueToNumber(context, answer, NULL) : NAN;
}

// The engine's timers are on the run loop of the thread that made it.
void script_idle(Script *script) {
  (void)script;
  CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0, false);
}

void script_heap(Script *script, double out[3]) {
  (void)script;
  out[0] = out[1] = out[2] = 0;
}

void script_collect_garbage(Script *script) { JSGarbageCollect(script->context); }

double call_number(Call *call, int at) { return JSValueToNumber(call->context, argument(call, at), NULL); }

bool call_has(Call *call, int at) {
  JSValueRef value = argument(call, at);
  return !JSValueIsUndefined(call->context, value) && !JSValueIsNull(call->context, value);
}

const char *call_text(Call *call, int at, size_t *size) {
  *size = 0;
  JSStringRef string = JSValueToStringCopy(call->context, argument(call, at), NULL);
  if (!string) return "";
  size_t room = JSStringGetMaximumUTF8CStringSize(string);
  if (call->text[at] != call->short_text[at]) free(call->text[at]);
  char *text = call->text[at] = room <= SHORT_TEXT ? call->short_text[at] : malloc(room);
  size_t written = JSStringGetUTF8CString(string, text, room);
  JSStringRelease(string);
  *size = written ? written - 1 : 0;
  return text;
}

const char *call_bytes(Call *call, int at, size_t *size) {
  JSValueRef value = argument(call, at);
  *size = 0;
  if (JSValueGetTypedArrayType(call->context, value, NULL) == kJSTypedArrayTypeNone) return NULL;
  JSObjectRef array = (JSObjectRef)value;
  *size = JSObjectGetTypedArrayByteLength(call->context, array, NULL);
  char *data = JSObjectGetTypedArrayBytesPtr(call->context, array, NULL);
  // The pointer is to the whole buffer.
  return data ? data + JSObjectGetTypedArrayByteOffset(call->context, array, NULL) : NULL;
}

void call_give_number(Call *call, double value) { call->answer = JSValueMakeNumber(call->context, value); }

void call_give_bool(Call *call, bool value) { call->answer = JSValueMakeBoolean(call->context, value); }

void call_give_text(Call *call, const char *text, size_t size) {
  call->answer = value_of_text(call->context, text, size);
}

void call_give_numbers(Call *call, const double *values, size_t count) {
  JSValueRef *all = malloc((count ? count : 1) * sizeof *all);
  // Numbers aren't objects the collector could take meanwhile.
  for (size_t i = 0; i < count; i++) all[i] = JSValueMakeNumber(call->context, values[i]);
  JSObjectRef array = JSObjectMakeArray(call->context, count, all, NULL);
  if (array) call->answer = array;
  free(all);
}

void call_give_bytes(Call *call, const char *bytes, size_t size) {
  call->answer = value_of_bytes(call->context, bytes, size);
}
