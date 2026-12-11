// Execute the real agent against a tiny Java API model, never a real target.
const fs=require('fs'), vm=require('vm'), assert=require('assert');
function method(type='boolean') {
    const m=function(){};m.returnType={className:type};m.overloads=[m];m.overload=()=>m;m.call=function(...args){m.called=args;return true;};return m;
}
for(const flags of [['root'],['frida'],['root','frida','debug','ssl','okhttp']]) {
    const exists=method(),init=method('void'),debug=method(),waiting=method(),root=method(),pin=method('void'),verify=method('java.util.List');
    const classes={
        'java.io.File':{exists},'android.os.Debug':{isDebuggerConnected:debug,waitingForDebugger:waiting},
        'com.scottyab.rootbeer.RootBeer':{isRooted:root},'javax.net.ssl.SSLContext':{init},
        'javax.net.ssl.X509TrustManager':{},'com.android.org.conscrypt.TrustManagerImpl':{verifyChain:verify},
        'okhttp3.CertificatePinner':{check:pin},
    };
    const context={console:{log(){},error(){}},Java:{available:true,perform:fn=>fn(),use:name=>{if(!classes[name])throw Error(name+' missing');return classes[name];},registerClass:()=>({$new:()=>({customTrust:true})}),array:(_,values)=>values}};
    const libraryRoot=__dirname+'/../assets/builtins/';
    const catalog=JSON.parse(fs.readFileSync(libraryRoot+'manifest.json','utf8'));
    const helpers=new Set();let source='';
    for(const id of flags){const entry=catalog.entries.find(e=>e.id===id);for(const file of entry.helpers||[]){if(!helpers.has(file)){helpers.add(file);source+=fs.readFileSync(libraryRoot+file,'utf8')+'\n';}}source+='\n(function(){\n'+fs.readFileSync(libraryRoot+entry.file,'utf8')+'\n})();\n';}
    vm.runInNewContext(source,context);
    const file=path=>({getAbsolutePath:()=>path});
    assert.equal(exists.implementation.call(file('/data/data/com.test/files/normal')),true);
    assert.equal(exists.implementation.call(file('/system/xbin/su')),!flags.includes('root'));
    assert.equal(exists.implementation.call(file('/data/local/tmp/frida-server')),!flags.includes('frida'));
    if(flags.includes('debug')){assert.equal(debug.implementation(),false);assert.equal(waiting.implementation(),false);assert.equal(root.implementation(),false);}
    if(flags.includes('ssl')){const self={};init.implementation.call(self,'keys','oldTrust','random');assert.equal(init.called[0],self);assert.equal(init.called[1],'keys');assert.equal(init.called[2][0].customTrust,true);const chain=[];assert.equal(verify.implementation(chain),chain);}
    if(flags.includes('okhttp'))assert.equal(pin.implementation(),undefined);
}
console.log('Dynamic built-ins: composable artifact hooks, original fallbacks and Java bypasses passed');
