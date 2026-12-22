// node scripts/extension.e2e.mjs (TREX_TEST_BROWSER = ruta a Brave o Chromium)
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { appendFile, cp, mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const temp = await mkdtemp(join(tmpdir(), "trex-e2e-"));
const extension = join(temp, "extension");
const browser = process.env.TREX_TEST_BROWSER || "C:/Program Files/BraveSoftware/Brave-Browser/Application/brave.exe";
function samplePdf() {
  const stream = "BT /F1 20 Tf 50 700 Td (PruebaTrexPDF) Tj ET";
  const objects = ["<< /Type /Catalog /Pages 2 0 R >>","<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",`<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`];
  let pdf="%PDF-1.4\n", entries="0000000000 65535 f \n";
  objects.forEach((o,i)=>{entries += String(pdf.length).padStart(10,"0")+" 00000 n \n";pdf+=`${i+1} 0 obj\n${o}\nendobj\n`});
  return pdf+`xref\n0 6\n${entries}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${pdf.length}\n%%EOF\n`;
}
const site = createServer((req, res) => {
  if(req.url==="/test.pdf"){res.writeHead(200,{"Content-Type":"application/pdf"});res.end(samplePdf());return}
  res.writeHead(200, {"content-type":"text/html; charset=utf-8"});
  res.end(`<!doctype html><title>Trex prueba</title>
  <input aria-label="Ciudad" value="Lima" maxlength="4">
  <input type=checkbox onclick="event.preventDefault()">
  <input autocomplete="one-time-code" value="SECRETO-OTP">
  <input autocomplete="cc-number" value="SECRETO-CC">
  <input type=password value="SECRETO-PASS">
  <div class="estado" hidden>Anterior</div><p class="estado">Listo</p>
  <div id="wc"></div><script>document.querySelector('#wc').attachShadow({mode:'open'}).innerHTML='<button onclick="this.textContent=\\'Hecho\\'">Componente</button>'</script>
  <article><h2>Piña</h2><button onclick="this.before(document.createElement('button'))">Añadir</button></article>
  <button draggable="true" ondragstart="event.dataTransfer.setData('text/plain','ok')">Origen</button>
  <button ondragover="event.preventDefault()" ondrop="this.textContent='Soltado'" ondblclick="this.textContent='Doble'" onmouseover="this.textContent='Encima'">Destino</button>
  <a href="/test.pdf">Informe</a>
  <button onclick="console.warn('SECRETO-CONSOLA');fetch('/log')">Diagnóstico</button>
  <button onclick="this.textContent='Error'">Comprar</button>
  <table><tr><th>Nombre</th><th>Precio</th></tr><tr><td>Piña</td><td>12</td></tr></table>
  <div id="panel" style="height:45px;overflow:auto" tabindex=0><p style="height:400px">Largo</p></div>
  ${Array.from({length:420},(_,i)=>'<button style="display:block">Fila '+(i+1)+'</button>').join("")}`);
});
let child, socket;
try {
  await cp(new URL("../extension/", import.meta.url), extension, {recursive:true});
  // Solo en esta copia desechable. No se conecta al navegador ni a la app de la persona.
  await appendFile(join(extension, "background.js"), "\nglobalThis.testTrex = run; globalThis.testControl = setControl; globalThis.testView = popupState;\n");
  site.listen(0,"127.0.0.1");
  await once(site, "listening");
  const url = "http://127.0.0.1:" + site.address().port + "/";
  const profile = join(temp,"profile");
  child = spawn(browser, ["--headless=new","--disable-background-networking","--no-first-run","--no-default-browser-check",
    "--remote-debugging-port=0","--user-data-dir="+profile,"--disable-extensions-except="+extension,"--load-extension="+extension,"about:blank"],
    {windowsHide:true,stdio:"ignore"});
  let worker, listUrl;
  for (let i=0;i<80 && !worker;i++) {
    await sleep(150);
    const port = (await readFile(join(profile,"DevToolsActivePort"),"utf8").catch(()=>"")).split("\n")[0];
    if (port) listUrl = "http://127.0.0.1:"+port+"/json/list";
    if (port) worker = (await fetch(listUrl).then(r=>r.json())).find(t=>t.type==="service_worker" && t.url.endsWith("/background.js"));
  }
  assert.ok(worker,"No se cargó la extensión en el perfil temporal.");
  socket = new WebSocket(worker.webSocketDebuggerUrl);
  await new Promise((resolve,reject)=>{socket.onopen=resolve;socket.onerror=reject});
  let id=0;
  function evaluate(expression, channel=socket) {
    return new Promise((resolve,reject)=>{
      const current=++id;
      const timer=setTimeout(()=>reject(new Error("Tiempo agotado")),30000);
      channel.onmessage=event=>{
        const msg=JSON.parse(event.data);
        if(msg.id!==current) return;
        clearTimeout(timer);
        if(msg.result?.exceptionDetails) reject(new Error(msg.result.exceptionDetails.exception?.description));
        else if(msg.error) reject(new Error(msg.error.message));
        else resolve(msg.result.result.value);
      };
      channel.send(JSON.stringify({id:current,method:"Runtime.evaluate",params:{expression,returnByValue:true,awaitPromise:true}}));
    });
  }
  for(let i=0;i<40 && !await evaluate("typeof testTrex==='function'");i++) await sleep(100);
  let tabId;
  const call=async (name, args={}, owner="a".repeat(32))=>{
    const params={owner,group:"Prueba",arguments:{tabId,...args}};
    return (await evaluate(`testTrex(${JSON.stringify(name)},${JSON.stringify(params)})`)).text;
  };
  tabId=Number((await call("tab_open",{url})).match(/tabId (\d+)/)[1]);
  const start=performance.now();
  const first=await call("read_page");
  const elapsed=performance.now()-start;
  const entire=await call("read_page",{mode:"all"});
  assert.ok(first.length < entire.length);
  console.log(`Lectura smart en ${Math.round(elapsed)} ms, ${first.length} caracteres frente a ${entire.length} en all`);
  assert.doesNotMatch(entire,/SECRETO/);
  const image=await call("screenshot",{labels:true,maxEdge:720});
  assert.match(image,/3 campos sensibles tapados/);
  assert.doesNotMatch(image,/SECRETO/);
  assert.doesNotMatch(first,/SECRETO/);
  assert.match(first,/Componente/);
  await assert.rejects(call("read_page",{},"b".repeat(32)),/otro chat/);
  await assert.rejects(call("fill_form",{fields:[{ref:"ref_1",value:"Arequipa"},{ref:"ref_2",checked:true}]}),/ref_1, ref_2/);
  await assert.rejects(call("type",{ref:"ref_3",text:"ejemplo"}),/verificación/);
  await call("wait_for",{selector:".estado",timeout:1});
  const ref=first.match(/(ref_\d+) button «Añadir»/)[1];
  await call("click",{ref});
  assert.match(await call("read_page",{mode:"changes"}),/ref_/);
  assert.ok((await call("read_page")).includes(ref+" button «Añadir»"));
  await call("scroll",{direction:"bottom"});
  assert.match(await call("read_page",{mode:"viewport"}),/Fila 420/);
  assert.match(await call("read_page",{mode:"interactive",offset:400}),/Fila 420/);
  console.log("OK privacidad, formularios, aislamiento, esperas, referencias, scroll y paginación");
  const find=await call("find",{query:"anadir",within:"Piña",role:"button"});
  assert.ok(find.includes(ref+" button «Añadir»"));
  const component=(await call("find",{query:"Componente"})).match(/(ref_\d+) button/)[1];
  await call("click",{ref:component});
  const accessible = await call("read_page",{mode:"accessibility",offset:400});
  assert.match(accessible,/Hecho/);
  assert.match(accessible,/Árbol de accesibilidad/);
  assert.deepEqual(JSON.parse(await call("extract")).items[1].cells,["Piña","12"]);
  assert.doesNotMatch(await call("read_page",{mode:"content"}),/SECRETO/);
  assert.equal(JSON.parse(await call("extract",{kind:"text",selector:"button",limit:1})).nextOffset,1);
  console.log("OK búsqueda contextual, interacción Shadow DOM y extracción");
  const batch=await call("browser_actions",{actions:[{action:"type",ref:"ref_1",text:"Puno"},{action:"wait_for",text:"Listo"}]});
  assert.match(batch,/Ejecutados 2\/2/);
  await assert.rejects(call("browser_actions",{actions:[{action:"upload_file"}]}),/no permitido/);
  await assert.rejects(call("browser_actions",{actions:[{action:"click",tabId,ref}]}),/no permitido/);
  await call("wait_until",{conditions:[{selector:".estado"},{text:"Listo"}],timeout:1});
  const panel=first.match(/(ref_\d+) region «Largo»/)[1];
  assert.match(await call("scroll_container",{ref:panel,direction:"bottom"}),/Posición [1-9]/);
  assert.match(await call("full_page",{maxEdge:1200}),/Página completa/);
  console.log("OK lotes, esperas múltiples, contenedor y captura de página completa");
  const byName=async query=>(await call("find",{query})).match(/(ref_\d+) (?:button|link) /)[1];
  const dest=await byName("Destino");
  await call("hover",{ref:dest});
  await call("wait_for",{text:"Encima",timeout:1});
  await call("double_click",{ref:dest});
  await call("wait_for",{text:"Doble",timeout:1});
  await call("drag_drop",{ref:await byName("Origen"),toRef:dest});
  await call("wait_for",{text:"Soltado",timeout:1});
  assert.match(await call("browser_actions",{actions:[{action:"click",ref:await byName("Comprar")}]}),/detenida/);
  await assert.rejects(call("download",{ref:await byName("Informe")}),/Activa Descargas/);
  await call("network_summary");
  await call("click",{ref:await byName("Diagnóstico")});
  const messages=await call("read_console");
  assert.match(messages,/warning/);
  assert.doesNotMatch(messages,/SECRETO/);
  assert.match(await call("network_summary"),/Fetch 200/);
  assert.match(await call("history"),/127.0.0.1/);
  const control=(key,value)=>evaluate(`testControl(${JSON.stringify({tabId,key,value})})`);
  for (const key of ["locked","blocked","paused"]) {
    await control(key,true);
    await assert.rejects(call("read_page"),/paus/);
    if (key!=="paused") assert.doesNotMatch(await call("tabs_list"),/Trex prueba/);
    await control(key,false);
    assert.match(await call("read_page"),/Trex prueba/);
  }
  console.log("OK gestos, permisos de descarga, diagnósticos, bloqueo y pausa");
  // El popup real conversa con el worker, sin depurar el navegador de la persona.
  await evaluate(`chrome.tabs.update(${tabId},{active:true})`);
  await evaluate("chrome.storage.local.set({token:'test'})");
  const popup=await evaluate('chrome.tabs.create({url:chrome.runtime.getURL("popup.html"),active:false})');
  await sleep(400);
  const target=(await fetch(listUrl).then(r=>r.json())).find(t=>t.url.endsWith("/popup.html"));
  const ui=new WebSocket(target.webSocketDebuggerUrl);
  try {
    await new Promise((resolve,reject)=>{ui.onopen=resolve;ui.onerror=reject});

    assert.equal(await evaluate('document.querySelector("#paired").hidden',ui),false);
    assert.equal(await evaluate('document.querySelector("#share").dataset.tab',ui),String(tabId));
    assert.equal(await evaluate('document.querySelector("#error").hidden',ui),true);
    await evaluate('document.querySelector("#locked").click()',ui);
    await sleep(200);
    await assert.rejects(call("read_page"),/paus/);
    await evaluate('document.querySelector("#locked").click()',ui);
    await sleep(200);
    await call("read_page");
    console.log("OK popup y mensajes de control");
  } finally {
    ui.close();
    await evaluate('chrome.storage.local.remove("token")');
    await evaluate(`chrome.tabs.remove(${popup.id})`);
  }
  await control("autoPause",true);
  await call("read_page");
  await evaluate(`chrome.debugger.sendCommand({tabId:${tabId}},"Input.dispatchKeyEvent",{type:"keyDown",key:"ArrowDown"})`);
  await assert.rejects(call("scroll",{direction:"top"}),/intervención/);
  await control("locked",false);
  await control("autoPause",false);
  await call("navigate",{url:url+"test.pdf"});
  await sleep(800);
  const pdf=await evaluate(`testTrex("read_pdf",{owner:"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",arguments:{tabId:${tabId}}}).then(r=>r.pdf)`);
  assert.equal(Buffer.from(pdf,"base64").toString(),samplePdf());
  console.log("OK lectura del PDF de prueba");
  await call("tab_close");
} finally {
  socket?.close();
  if(child?.pid && child.exitCode===null) { const ended=once(child,"exit"); child.kill(); await ended; }
  site.close();
  await rm(temp,{recursive:true,force:true,maxRetries:10,retryDelay:200});
}
