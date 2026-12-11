Java.perform(function () {
    const attempt = F1Builtin.attempt;
            attempt('ssl/SSLContext', function () {
                const manager = Java.registerClass({ name: 'com.f1tool.TrustManager' + Date.now(), implements: [Java.use('javax.net.ssl.X509TrustManager')], methods: {
                    checkClientTrusted: function () {}, checkServerTrusted: function () {},
                    getAcceptedIssuers: function () { return Java.array('java.security.cert.X509Certificate', []); }
                }});
                const init = Java.use('javax.net.ssl.SSLContext').init.overload('[Ljavax.net.ssl.KeyManager;', '[Ljavax.net.ssl.TrustManager;', 'java.security.SecureRandom');
                init.implementation = function (keys, trust, random) { return init.call(this, keys, [manager.$new()], random); };
                return 1;
            });
            attempt('ssl/Conscrypt', function () {
                const trust = Java.use('com.android.org.conscrypt.TrustManagerImpl'); let count = 0;
                if (trust.verifyChain) trust.verifyChain.overloads.forEach(function (method) {
                    method.implementation = function (chain) { return chain; }; count++;
                });
                if (trust.checkTrustedRecursive) trust.checkTrustedRecursive.overloads.forEach(function (method) {
                    method.implementation = function () { return Java.use('java.util.ArrayList').$new(); }; count++;
                }); return count;
            });

});
