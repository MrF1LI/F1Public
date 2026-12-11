// App-scoped HTTP observations. Original calls execute exactly once; TLS and proxy settings stay unchanged.
'use strict';
Java.perform(function () {
    const MAX_BODY = 32768, MAX_HEADERS = 16384;
    const hooked = new Set();
    const Base64 = Java.use('android.util.Base64');
    function notice(text) { console.log('[API capture] ' + text); }
    function emit(method, url, headers, bytes, complete, source) {
        if (!/^https?:\/\//.test(url) || url.length > 4096) return;
        let size = 0;
        const selected = [];
        for (const pair of headers) {
            size += encodeURIComponent(pair[0] + pair[1]).replace(/%[A-F\d]{2}/gi, 'x').length;
            if (size > MAX_HEADERS || selected.length >= 200) { complete = false; break; }
            selected.push(pair);
        }
        let body = bytes || [];
        if (body.length > MAX_BODY) {body = Array.prototype.slice.call(body, 0, MAX_BODY);complete = false;}
        send({kind:'f1-http-request',method:String(method),url:String(url),headers:selected,
            body_base64:body.length ? String(Base64.encodeToString(Java.array('byte',body),2)) : '',body_complete:complete,source:source});
    }
    function okhttp(factory, name) {
        if (hooked.has(name)) return;
        try {
            const Class = factory.use(name);
            const intercept = Class.intercept.overloads.find(o => o.argumentTypes.length === 1);
            if (!intercept) return;
            const prefix = name.startsWith('com.android.') ? 'com.android.okhttp.okio.Buffer' : name.startsWith('com.squareup.') ? 'okio.Buffer' : 'okio.Buffer';
            intercept.implementation = function (chain) {
                // Observe final network request after application interceptors have filled auth/query fields.
                try {
                    const request = chain.request();
                    const h = request.headers(), headers = [];
                    for (let i=0;i<h.size();i++) headers.push([String(h.name(i)),String(h.value(i))]);
                    const body = request.body();let bytes=[], complete=true;
                    if (body) {
                        let replayable = false;
                        try {replayable = !body.isOneShot() && !body.isDuplex();} catch (_) {
                            // Older versions lack replayability flags. Only built-in, in-memory bodies are copied.
                            replayable = /RequestBody\$[12]$/.test(String(body.$className));
                        }
                        const length = Number(body.contentLength());
                        if (replayable && length >= 0 && length <= MAX_BODY) {
                            const buffer = factory.use(prefix).$new();
                            body.writeTo(buffer);bytes = buffer.readByteArray();
                        } else {complete=false;}
                    }
                    emit(String(request.method()),String(request.url()),headers,bytes,complete,'Frida '+name);
                } catch (error) {notice('Request observation failed: '+error);}
                return intercept.call(this,chain);
            };
            hooked.add(name);notice('Listening: '+name);
        } catch (_) { /* Optional stack may not be loaded in this class loader yet. */ }
    }
    function connection(factory, name) {
        if (hooked.has(name)) return;
        try {
            const Class = factory.use(name);
            let installed = false;
            for (const method of ['getInputStream','getResponseCode']) {
                try {
                    const original = Class[method].overload();
                    original.implementation = function () {
                        try {
                            const headers = [];let complete = !this.getDoOutput();
                            try {
                                const entries = this.getRequestProperties().entrySet().iterator();
                                while (entries.hasNext()) {
                                    const item = Java.cast(entries.next(), Java.use('java.util.Map$Entry'));
                                    const values = Java.cast(item.getValue(),Java.use('java.util.List'));
                                    for (let i=0;i<values.size();i++) headers.push([String(item.getKey()),String(values.get(i))]);
                                }
                            } catch (_) {complete=false;}
                            emit(String(this.getRequestMethod()),String(this.getURL()),headers,[],complete,'Frida '+name);
                        } catch (error) {notice('URL connection observation failed: '+error);}
                        return original.call(this);
                    };
                    installed = true;
                } catch (_) {}
            }
            if (installed) {hooked.add(name);notice('Listening: '+name+' (streaming request bodies require proxy HAR)');}
        } catch (_) {}
    }
    // Retry for dynamically loaded libraries and alternate application class loaders.
    function install() {
        const names=['okhttp3.internal.http.CallServerInterceptor','com.squareup.okhttp.internal.http.CallServerInterceptor','com.android.okhttp.internal.http.CallServerInterceptor'];
        for (const name of names) okhttp(Java.classFactory,name);
        for (const name of ['com.android.okhttp.internal.huc.HttpURLConnectionImpl','com.android.okhttp.internal.huc.HttpsURLConnectionImpl','sun.net.www.protocol.http.HttpURLConnection']) connection(Java.classFactory,name);
        try {
            Java.enumerateClassLoaders({onMatch(loader) {
                try {const factory=Java.ClassFactory.get(loader);for (const name of names) okhttp(factory,name);} catch (_) {}
            },onComplete(){}});
        } catch (_) {}
    }
    install();
    notice('Use the selected app to generate requests. Capture covers supported OkHttp/Retrofit clients; native/QUIC and renamed clients may need proxy HAR import.');
    setInterval(function(){Java.perform(install);},3000);
});
