Java.perform(function () {
    F1Builtin.artifact(function (path) { return /frida|re\.frida|linjector/i.test(path); });
    console.log('[frida] Artifact filter installed');
});
