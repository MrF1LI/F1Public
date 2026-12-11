Java.perform(function () {
    const attempt = F1Builtin.attempt;
            attempt('okhttp', function () {
                const pinner = Java.use('okhttp3.CertificatePinner'); let count = 0;
                ['check', 'check$okhttp'].forEach(function (name) {
                    if (!pinner[name]) return;
                    pinner[name].overloads.forEach(function (method) {
                        if (method.returnType.className === 'void') { method.implementation = function () {}; count++; }
                    });
                }); return count;
            });

});
