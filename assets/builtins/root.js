Java.perform(function () {
    const attempt = F1Builtin.attempt;
        F1Builtin.artifact(function (path) { return ['su','busybox','magisk','supersu.apk'].includes(path.split('/').pop().toLowerCase()); });

            attempt('root/RootBeer', function () {
                const root = Java.use('com.scottyab.rootbeer.RootBeer'); let count = 0;
                ['isRooted', 'isRootedWithoutBusyBoxCheck', 'checkForSuBinary', 'checkForMagiskBinary', 'detectTestKeys', 'checkForRootNative', 'checkForRWPaths', 'checkForDangerousProps', 'detectRootManagementApps', 'detectPotentiallyDangerousApps'].forEach(function (name) {
                    if (!root[name]) return;
                    root[name].overloads.forEach(function (method) {
                        if (method.returnType.className === 'boolean') { method.implementation = function () { return false; }; count++; }
                    });
                }); return count;
            });

});
