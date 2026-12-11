// Shared helpers for the bundled Java hooks. Enabled scripts share one agent.
globalThis.F1Builtin = (function () {
    const filters = []; let installed = false;
    return {
        attempt: function (name, fn) {
            try { console.log('[' + name + '] Installed ' + fn() + ' hooks'); }
            catch (e) { console.log('[' + name + '] Unavailable: ' + e.message); }
        },
        artifact: function (predicate) {
            filters.push(predicate);
            if (installed) return;
            const exists = Java.use('java.io.File').exists;
            exists.implementation = function () {
                const path = String(this.getAbsolutePath());
                if (filters.some(function (test) { return test(path); })) return false;
                return exists.call(this);
            };
            installed = true;
        }
    };
})();
