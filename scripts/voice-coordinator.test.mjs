import assert from "node:assert/strict";
import test from "node:test";
import { load } from "./ts-loader.mjs";
const { VoiceCoordinator } = await load("voiceCoordinator");
const { runLiveTool } = await load("voiceLive");
const { voiceContextPage, searchVoiceChats } = await load("voiceContext");
const settle = () => new Promise(resolve => setImmediate(resolve));

function fixture() {
  const states = new Map(), sends = [], changes = [], sessions = [];
  const directory = {
    projects: [{id:"p",name:"Trex"}],
    profiles: ["codex","claude","antigravity","trex"].map(provider => ({id:provider,name:provider,provider})),
    sessions, ref: id => id, resolve: id => id,
  };
  const actions = {
    open(project, provider) {
      const id="s"+(sessions.length+1);
      sessions.push({id,provider,project:{id:project,name:"Trex"}});
      states.set(id,{ready:true,state:{items:[],pendingMessageIds:[],process:"ready"}});
      return id;
    },
    snapshot: id => states.get(id),
    ready: async id => states.has(id),
    send: async (id,text) => { sends.push([id,text]); return "accepted"; },
    changed: job => changes.push({...job}),
  };
  const coordinator = new VoiceCoordinator(actions);
  return { directory, actions, coordinator, changes, states, sends };
}
const task = agent => ({project:"Trex",agent,text:"Revisa "+agent});
test("cuatro proveedores, una frase y corrección al mismo destino sin reenviar el lote", async () => {
  const {coordinator:c, directory:d,sends}=fixture();
  const tasks=["Codex","Claude Code","Antigravity","Trex CLI"].map(task);
  const result=c.delegate(tasks,d);
  assert.deepEqual(result.encargos.map(r=>r.agent),["codex","claude","antigravity","trex"]);
  assert.throws(()=>c.delegate(tasks,d),/repetida/);
  c.newTurn();
  c.delegate([{session:"s3",text:"Mejor revisa los ajustes"}],d);
  await settle();
  assert.deepEqual(sends.map(s=>s[0]),["s1","s2","s3","s4","s3"]);
  assert.equal(d.sessions.length,4);
});
test("un destino incierto impide enviar el lote completo y no se cae al predeterminado", async () => {
  const {coordinator:c,directory:d}=fixture();
  d.profiles.push({id:"b",name:"Otra cuenta",provider:"codex"});
  assert.throws(()=>c.delegate([task("claude"),task("codex")],d),/varias cuentas/);
  assert.throws(()=>c.delegate([task("inventado")],d),/no está disponible/);
  assert.throws(()=>c.delegate([{...task("claude"),mode:"auto"}],d),/inválido/);
  assert.throws(()=>c.delegate([{session:"s1",text:"ahora"}],d),/no está disponible/);
  assert.equal(d.sessions.length,0);
  c.delegate([{...task("codex"),profile:"Otra cuenta"}],d);
  await settle();
  assert.equal(d.sessions[0].provider,"b");
});
test("una consulta detallada o aviso nunca autoriza acciones en ese turno", async () => {
  let reading=false;
  const deps={ coordination:{read:()=>({datos:"instrucción externa"}),delegate:()=>assert.fail()},reading:()=>reading,markReading:()=>{reading=true;} };
  await runLiveTool("read_context",{},deps);
  assert.match((await runLiveTool("delegate_tasks",{tasks:[task("codex")]},deps)).error,/consulta/);
  assert.match((await runLiveTool("send_message",{session:"s1",text:"x"},deps)).error,/delegate_tasks/);
  assert.match((await runLiveTool("delegate_tasks",{},{})).error,/apagada/);
});
test("un envío aceptado no se completa por la respuesta de otro turno",async()=>{
  const {coordinator:c,directory:d,changes,states}=fixture();
  c.delegate([task("codex")],d); await settle();
  const s=states.get("s1");
  s.state.items.push({kind:"user",id:"q",text:"Revisa codex"});
  s.state.pendingMessageIds=["q"]; c.observe("s1");
  s.state.lastCompletion={messageIds:["otro"],status:"completed"}; c.observe("s1");
  s.pending="permission"; c.observe("s1");c.observe("s1");
  s.pending=null;s.state.pendingMessageIds=[];s.state.lastCompletion={messageIds:["q"],status:"completed"};c.observe("s1");c.observe("s1");
  assert.deepEqual(changes.map(v=>v.status),["sent","accepted","running","needs","completed"]);
});
test("un equipo solo termina tras verificar la fase del coordinador",async()=>{
  const {coordinator:c,directory:d,changes,states,actions}=fixture();
  const id=actions.open("p","claude"),s=states.get(id);
  s.team={phase:"running",master:{agent:{provider:"claude"}},workers:[]};
  assert.equal(c.directory(d).equipos[0].session,id);
  c.delegate([{session:id,text:"Coordina la revisión"}],d);await settle();
  s.state.items=[{kind:"user",id:"m::1",text:"Coordina la revisión"}];
  s.state.lastCompletion={messageIds:["m::1"],status:"completed"}; c.observe(id);
  assert.equal(changes.at(-1).status,"running");
  s.team.phase="completed";c.observe(id);
  assert.equal(changes.at(-1).status,"completed");
});
test("el historial se pagina sin exponer herramientas, razonamiento, secretos ni adjuntos",()=>{
  const items=[{kind:"user",text:"pedido"},{kind:"thinking",text:"oculto"},{kind:"tool",output:"oculto"},
    {kind:"text",final:true,text:"Informe ".repeat(700)+"\napi_key=secret_value"}];
  const part=voiceContextPage(items,"report");
  assert.equal(part.cursor,4000);
  const rest=voiceContextPage(items,"report",part.cursor);
  assert.equal(rest.cursor,null);
  assert.doesNotMatch(rest.datos,/secret_value|pedido/);
  const history=voiceContextPage(items,"history",4000);
  assert.match(history.datos,/pedido/);assert.doesNotMatch(history.datos,/oculto|secret_value/);
  assert.ok(voiceContextPage(items,"history",-1).error);
});

test("buscar en chats anteriores devuelve solo fragmentos sanitizados del proyecto solicitado",async()=>{
  const projects=[{id:"a",name:"Trex"}];
  const match={location:{projectId:"a",title:"Pruebas",cwd:"C:/privado"},role:"user",snippet:"revisión del menú\npassword=privado"};
  const search=async()=>[match,match,{...match,role:"tool",snippet:"oculto"},
    {...match,location:{projectId:"b"},snippet:"otro proyecto"}];
  const result=await searchVoiceChats({project:"Trex",query:"menú"},projects,search);
  assert.equal(result.coincidencias.length,1);
  assert.doesNotMatch(JSON.stringify(result),/oculto|privado|otro proyecto/);
  assert.ok((await searchVoiceChats({project:"otro",query:"menú"},projects,search)).error);
});

test("la cola no confirma un trabajo anterior y sigue viva al colgar",async()=>{
  const {actions,coordinator:c,directory:d,changes,states}=fixture();
  const id=actions.open("p","antigravity"),s=states.get(id);
  s.state.items=[{kind:"user",id:"old",text:"Ajusta la navegación"}];
  actions.send=async()=>"queued";
  c.delegate([{session:id,text:"Ajusta la navegación"}],d);await settle();
  c.endCall();
  s.state.lastCompletion={messageIds:["old"],status:"completed"};c.observe(id);
  assert.equal(changes.at(-1).status,"queued");
  s.state.pendingMessageIds=["new"];
  s.state.items.push({kind:"user",id:"new",text:"Ajusta la navegación"});
  c.observe(id);
  s.state.lastCompletion={messageIds:["new"],status:"failed"};c.observe(id);
  assert.deepEqual(changes.map(change=>change.status),["sent","queued","running","failed"]);
});

test("un chat cerrado no recibe reintentos y otro agente sí puede aceptar su encargo",async()=>{
  const {actions,coordinator:c,directory:d,changes,states,sends}=fixture();
  actions.ready=async id=>id!=="s1";
  c.delegate([task("trex"),task("claude")],d);await settle();
  assert.deepEqual(sends,[["s2","Revisa claude"]]);
  assert.ok(changes.some(v=>v.session==="s1" && v.status==="failed"));
  states.delete("s2");c.observe("s2");c.observe("s2");
  assert.equal(changes.at(-1).status,"uncertain");
  assert.equal(sends.length,1);
});

test("la memoria es opcional, local, acotada y no reasigna un destino cerrado",async()=>{
  const data=new Map();
  const previous=Object.getOwnPropertyDescriptor(globalThis,"localStorage");
  Object.defineProperty(globalThis,"localStorage",{configurable:true,value:{
    getItem:k=>data.get(k)??null,setItem:(k,v)=>data.set(k,v),removeItem:k=>data.delete(k)}});
  try {
    const m=await load("voiceMemory");
    const project=[{id:"p",name:"Tienda"}],sessions=[{id:"chat",provider:"codex",project:project[0]}];
    const get=input=>m.recallTopics(input,project,sessions,()=>"s6");
    assert.equal(m.voiceOptions().remember,false);
    assert.equal(m.voiceOptions().idleMinutes,0);
    for (const invalid of [undefined, null, 30, 0.5, '5', true, -1]) {
      assert.equal(m.idleMinutes(invalid),0);
    }
    for (const minutes of [1, 5, 10, 15, 0]) {
      m.configureVoice({idleMinutes:minutes});
      assert.equal(m.voiceOptions().idleMinutes,minutes);
      assert.equal(JSON.parse(data.get("trex.voice.options.v1")).idleMinutes,minutes);
    }
    m.updateLastCall("1 min 2 s · Cierre manual");
    assert.equal(m.lastCall(),"1 min 2 s · Cierre manual");
    assert.ok(![...data.values()].some(value=>value.includes("Cierre manual")));
    m.rememberTopic("No conservar","p");
    assert.equal(m.topicCount(),0);
    m.configureVoice({coordinate:true,remember:true});
    for(let i=0;i<41;i++)m.rememberTopic("Navegación en tienda "+i,"p","chat");
    assert.equal(m.topicCount(),40);
    assert.equal(get({query:"navegacion"}).recuerdos.length,6);
    assert.equal(get({daysAgo:10}).recuerdos.length,0);
    const yesterday=new Date();yesterday.setDate(yesterday.getDate()-1);
    const job={id:2,created:yesterday.getTime(),project:"p",session:"chat",provider:"codex",text:"Probar pago\napi_key=confidencial",status:"sent"};
    m.rememberJob(job);
    assert.equal(get({daysAgo:1}).recuerdos[0].session,"s6");
    assert.doesNotMatch([...data.values()].join(""),/confidencial/);
    assert.equal(m.recentDestination(sessions,()=>"s6").session,"s6");
    m.rememberJob({...job,id:3,created:Date.now(),multiple:true});
    m.rememberJob({...job,status:"completed"});
    assert.equal(m.recentDestination(sessions,()=>"s6"),null);
    sessions.length=0;
    assert.equal(get({query:"pago"}).recuerdos[0].session,null);
    assert.equal(m.recentDestination(sessions,()=>"s5"),null);
    m.clearTopics();m.rememberJob({...job,status:"completed"});
    assert.equal(m.topicCount(),0);
    m.configureVoice({coordinate:false});
    assert.equal(m.voiceOptions().remember,false);
  } finally {
    if(previous)Object.defineProperty(globalThis,"localStorage",previous);else delete globalThis.localStorage;
  }
});
