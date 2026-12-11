// Validate capture hooks without a device or Frida runtime.
const assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const packets=[];let calls=0,writes=0;
const hook={argumentTypes:[{}],call(){calls++;return 'response';}};
const classes={
 'android.util.Base64':{encodeToString(bytes){return Buffer.from(bytes.map(b=>b&255)).toString('base64');}},
 'okhttp3.internal.http.CallServerInterceptor':{intercept:{overloads:[hook]}},
 'okio.Buffer':{$new(){return {bytes:[],readByteArray(){return this.bytes;}};}}
};
const use=name=>{if(!(name in classes))throw new Error('not loaded');return classes[name];};
let install;
const context={Java:{perform:f=>f(),use,classFactory:{use},array:(_type,data)=>data,enumerateClassLoaders:callbacks=>callbacks.onComplete()},console:{log(){}},send:p=>packets.push(p),setInterval:fn=>{install=fn;}};
vm.runInNewContext(fs.readFileSync('assets/api_capture.js','utf8'),context);
function request(oneShot=false,length=5) {return {headers(){return {size:()=>2,name:i=>['Authorization','Content-Type'][i],value:i=>['Bearer fixture','application/json'][i]};},body(){return {isOneShot:()=>oneShot,isDuplex:()=>false,contentLength:()=>length,writeTo(buffer){writes++;buffer.bytes=[104,101,108,108,111];}};},method:()=> 'POST',url:()=> 'https://api.test/v1/test.?parameter=value'};}
assert.equal(hook.implementation.call({}, {request:()=>request()}),'response');
assert.equal(calls,1);assert.equal(writes,1);
assert.equal(packets[0].body_base64,Buffer.from('hello').toString('base64'));
assert.equal(packets[0].headers[0][1],'Bearer fixture');assert.equal(packets[0].body_complete,true);
hook.implementation.call({}, {request:()=>request(true)});
assert.equal(calls,2);assert.equal(writes,1);assert.equal(packets[1].body_complete,false);
hook.implementation.call({}, {request:()=>request(false,1000000)});
assert.equal(calls,3);assert.equal(writes,1);assert.equal(packets[2].body_complete,false);
const implementation=hook.implementation;install();assert.equal(hook.implementation,implementation);
console.log('API capture agent: original call once, final URL/headers/body, one-shot and oversized bodies, idempotent hooks passed.');
