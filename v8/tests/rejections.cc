// Run against a freshly built libscript on its target platform.
// c++ -Icrates/script/include v8/tests/rejections.cc -L. -lscript -o rejections
// LD_LIBRARY_PATH=. ./rejections
#include "script.h"

#include <cstdio>

int main() {
  const char code[] = R"js(
    const reports = [];
    function hostRejected(promise, reason) {
      reports.push([promise, reason]);
    }

    // A closed reader rejects inside the executor, before await attaches.
    async function read() {
      await new Promise((_, reject) => reject(new Error("closed")));
    }
    read().catch(() => {});

    const handled = Promise.reject(1);
    Promise.resolve().then(() => {}).then(() => handled.catch(() => {}));

    const error = new Error("unhandled");
    const uncaught = Promise.reject(error);
    function check() {
      return Number(reports.length === 1 &&
                    reports[0][0] === uncaught && reports[0][1] === error);
    }
  )js";
  Script *script = script_new("", [](const char *line) { std::puts(line); });
  if (!script) return 1;
  bool ok = script_run(script, "rejections.js", code, sizeof(code) - 1, nullptr) &&
            script_call(script, "check", nullptr, 0) == 1;
  script_free(script);
  if (!ok) std::puts("Expected only the uncaught promise and its original reason");
  return ok ? 0 : 1;
}
