Java.perform(function () {
    const attempt = F1Builtin.attempt;
            attempt('anti-debug', function () {
                const debug = Java.use('android.os.Debug');
                debug.isDebuggerConnected.implementation = function () { return false; };
                debug.waitingForDebugger.implementation = function () { return false; };
                return 2;
            });

});
