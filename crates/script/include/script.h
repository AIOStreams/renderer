// What the renderer asks of a JavaScript engine. v8/script.cc is the one for V8.
//
// A `Script` belongs to the thread that made it. Promise callbacks have to have run by the time
// `script_run` and `script_call` return.
#pragma once
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#else
#include <stdbool.h>
#endif

typedef struct Script Script;
// One call from a script into the host, gone once it returns.
typedef struct Call Call;

enum { ARG_NUMBER, ARG_TEXT, ARG_BYTES };
typedef struct {
  int kind;
  double number;
  const char *data;
  size_t size;
} Arg;

// Null when the engine can't run here, with the reason logged. `flags` are V8's, and JavaScriptCore takes
// `--inspectable` for Safari's Web Inspector.
Script *script_new(const char *flags, void (*log)(const char *text));
void script_free(Script *);
const char *script_version(void);

// Calls of `host.<name>` reach the handler with `op`.
void script_define(Script *, const char *name, int op);
void script_handle(void (*handler)(Call *, int op));

// 16 numbers scripts see as the Float64Array `host.numbers`, which saves making an array for each answer.
double *script_numbers(Script *);

// Runs a file. Its compiled form is read from `cache`, or written there by `script_keep`.
bool script_run(Script *, const char *name, const char *code, size_t size, const char *cache);
void script_keep(Script *);

// Calls a global function. NaN unless it returns a number.
double script_call(Script *, const char *function, const Arg *args, int count);

// Room for the engine's own work.
void script_idle(Script *);

// In MB: what objects take, what the heap holds, and what is kept outside it.
void script_heap(Script *, double out[3]);
void script_collect_garbage(Script *);

// What a call was given. Text and bytes last as long as the call.
double call_number(Call *, int at);
bool call_has(Call *, int at);
const char *call_text(Call *, int at, size_t *size);
const char *call_bytes(Call *, int at, size_t *size);

// What it answers, undefined unless one of these is used.
void call_give_number(Call *, double value);
void call_give_bool(Call *, bool value);
void call_give_text(Call *, const char *text, size_t size);
void call_give_numbers(Call *, const double *values, size_t count);
void call_give_bytes(Call *, const char *bytes, size_t size);

#ifdef __cplusplus
}
#endif
