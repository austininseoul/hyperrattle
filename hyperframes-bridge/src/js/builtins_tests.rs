use crate::js::Interp;

fn run(src: &str) -> String {
    let mut it = Interp::new(5_000_000);
    let r = it.eval_script(src).and_then(|v| it.drain_jobs().map(|()| v));
    match r.and_then(|_| it.eval_script("typeof out === 'undefined' ? 'unset' : String(out)")) {
        Ok(v) => v.to_js_string(),
        Err(e) => format!("ERR {}", e.message),
    }
}

#[test]
fn globals_exist() {
    let names = "JSON Promise Date Intl structuredClone setTimeout clearTimeout setInterval clearInterval \
        queueMicrotask performance crypto encodeURIComponent decodeURIComponent atob btoa URLSearchParams \
        TextEncoder Symbol Float32Array Uint8Array Map Set WeakMap WeakSet Reflect";
    for n in names.split_whitespace() {
        assert_ne!(run(&format!("out = typeof {n}")), "undefined", "{n}");
    }
}

#[test]
fn library() {
    for (src, want) in [
        ("out = JSON.stringify({a:[1,'x',null,undefined],b:undefined,c:{d:true}})", r#"{"a":[1,"x",null,null],"c":{"d":true}}"#),
        ("out = JSON.stringify({a:1,b:[2]}, null, 2)", "{\n  \"a\": 1,\n  \"b\": [\n    2\n  ]\n}"),
        ("out = JSON.stringify({a:1,b:2,c:{toJSON(){return 'j'}}}, ['a','c'])", r#"{"a":1,"c":"j"}"#),
        ("out = JSON.stringify({a:1}, (k,v)=> typeof v==='number'? v*2 : v)", r#"{"a":2}"#),
        ("var o={}; o.o=o; try{JSON.stringify(o)}catch(e){out=e.name}", "TypeError"),
        (r#"out = JSON.parse('{"a":[1,2,"\\u0041"]}').a.join()"#, "1,2,A"),
        (r#"out = JSON.parse('{"a":1,"b":2}', (k,v)=> k==='b'? undefined : v); out = JSON.stringify(out)"#, r#"{"a":1}"#),
        ("out = 'a b c'.lastIndexOf(' ')+'x'.concat(1).at(-1)", "31"),
        ("try{JSON.parse('{')}catch(e){out=e.name}", "SyntaxError"),
        ("var s=[]; Promise.resolve(1).then(v=>v+1).finally(()=>0).then(v=>{out=v})", "2"),
        ("new Promise((_,r)=>r(new Error('x'))).catch(e=>{out=e.message})", "x"),
        ("Promise.all([1,new Promise(r=>setTimeout(()=>r(2),5))]).then(v=>{out=v.join()})", "1,2"),
        ("Promise.allSettled([1,Promise.reject(2)]).then(v=>{out=v[1].status+v[1].reason})", "rejected2"),
        ("Promise.race([new Promise(()=>0),3]).then(v=>{out=v})", "3"),
        ("Promise.any([Promise.reject(1)]).catch(e=>{out=e.name})", "AggregateError"),
        ("async function f(){const a=await Promise.resolve(4); return a+1} f().then(v=>{out=v})", "5"),
        ("out = new Date().getTime()+','+Date.now()", "0,0"),
        ("out = new Date(2024,0,31,13,5).toISOString()", "2024-01-31T13:05:00.000Z"),
        ("out = new Date('2024-03-05T10:00:00+02:00').getUTCHours()", "8"),
        ("var d=new Date('2024-01-31'); d.setMonth(1); out=d.getDate()+'/'+d.getMonth()+'/'+d.getDay()", "2/2/6"),
        ("out = new Date('March 5, 2024').toLocaleDateString('en-US',{weekday:'short',month:'long',day:'numeric',year:'numeric'})", "Tue, March 5, 2024"),
        ("out = new Date(0).toLocaleDateString()+'|'+new Date(0).toLocaleTimeString()", "1/1/1970|12:00:00 AM"),
        ("out = (1234567.891).toLocaleString()", "1,234,567.891"),
        ("out = (-1234.5).toLocaleString('en-US',{style:'currency',currency:'USD'})", "-$1,234.50"),
        ("var f=new Intl.NumberFormat('en-US',{notation:'compact'}); out=[1234,999999,45600000,7].map(f.format).join()", "1.2K,1M,46M,7"),
        ("out = new Intl.NumberFormat('en-US',{style:'percent',maximumFractionDigits:1}).format(0.1234)", "12.3%"),
        ("out = Intl.NumberFormat().formatToParts(1000.5).map(p=>p.type).join()", "integer,group,integer,decimal,fraction"),
        ("var a={m:new Map([[1,{b:2}]]),d:new Date(5)}; var c=structuredClone(a); out=c.m.get(1).b+c.d.getTime()+(c.m!==a.m)", "8"),
        ("out = btoa('hi!?')+atob('aGkhPw==')", "aGkhPw==hi!?"),
        ("var p=new URLSearchParams('?a=1&b=x+y'); p.set('a','2'); out=p.get('b')+p.toString()", "x ya=2&b=x+y"),
        ("var a=new Float32Array(3); a[1]=2; out=a.length+a.join()+(a instanceof Float32Array)", "30,2,0true"),
        ("out = new Uint8Array([257,-1]).join()+new TextEncoder().encode('é').join()", "1,255195,169"),
        ("class M extends Map{inc(k){return this.set(k,(this.get(k)||0)+1)}} out=new M().inc('a').inc('a').get('a')", "2"),
        ("var n=0; var t=setTimeout(()=>n=1); clearTimeout(t); setTimeout(()=>{out=n})", "0"),
    ] {
        assert_eq!(run(src), want, "{src}");
    }
}
