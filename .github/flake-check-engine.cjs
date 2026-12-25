const WebSocket=require(process.argv[2]);const fs=require('fs');const {randomUUID}=require('crypto');const {spawn,execFileSync}=require('child_process');
const root=process.argv[3],bin=process.argv[4],port=+process.argv[5];const rounds=+(process.argv[6]||30);
const demo=root+'/home/demo';fs.mkdirSync(demo,{recursive:true});fs.mkdirSync(root+'/data',{recursive:true});
const git=(...a)=>execFileSync('git',['-C',demo,'-c','user.name=t','-c','user.email=t@t',...a]).toString();
git('init','-q','-b','main');fs.writeFileSync(demo+'/a.txt','one\n');git('add','-A');git('commit','-qm','base');fs.writeFileSync(demo+'/a.txt','two\n');fs.writeFileSync(demo+'/b.txt','new\n');
const env={PATH:'/usr/bin:/bin:/usr/sbin:/sbin',TMPDIR:process.env.TMPDIR,USER:process.env.USER,HOME:root+'/home',ZERON_DATA_DIR:root+'/data',ZERON_IPC_PORT:String(port),ZERON_EDGE_URL:'http://127.0.0.1:9',ZERON_NO_HARNESS_UPDATE_CHECKS:'1',ZERON_NO_LOGIN_SHELL:'1',ZERON_HARNESS:'mock',ZERON_MOCK_DELAY_MS:'8'};
const log=fs.openSync(root+'/engine.log','a');const eng=spawn(bin,['headless'],{env,stdio:['ignore',log,log]});let ended=null;eng.on('exit',(c,s)=>{ended={c,s,at:Date.now()};console.log('engine exit',c,s)});
const sleep=ms=>new Promise(r=>setTimeout(r,ms));setTimeout(()=>{console.log('TIMEOUT');eng.kill('SIGKILL');process.exit(2)},240000);
(async()=>{let tok;for(let i=0;i<100&&!tok;i++){await sleep(200);try{tok=fs.readFileSync(root+'/data/ipc-token','utf8').trim()}catch{}}
let ws;for(let i=0;i<50;i++){try{ws=new WebSocket('ws://127.0.0.1:'+port,{headers:{authorization:'Bearer '+tok}});await new Promise((r,j)=>{ws.once('open',r);ws.once('error',j)});break}catch(e){await sleep(300)}}
let id=0;const w={},streams={};let shown=0;
ws.on('message',m=>{const f=JSON.parse(m);if(streams[f.id]){if(shown++<2)console.log('frame',String(m).slice(0,260));streams[f.id](f);return}const p=w[f.id];if(!p)return;delete w[f.id];f.err!==undefined?p[1](new Error(typeof f.err==='string'?f.err:JSON.stringify(f.err))):p[0](f.ok)});
ws.on('close',()=>{for(const k in w)w[k][1](new Error('socket closed'))});ws.on('error',()=>{});
const call=(method,params)=>new Promise((r,j)=>{const i=++id;w[i]=[r,j];ws.send(JSON.stringify({id:i,method,params}))});
const status={};const walk=o=>{if(Array.isArray(o))o.forEach(walk);else if(o&&typeof o==='object'){if(o.chatId&&o.status)status[o.chatId]=o.status;Object.values(o).forEach(walk)}};
{const i=++id;streams[i]=walk;ws.send(JSON.stringify({id:i,method:'WatchSessions',params:{}}))}
const d=await call('LocalDevice',{});const s=randomUUID(),c=randomUUID();
await call('Mutate',{op:'createSpace',spaceId:s,deviceId:d.deviceId,path:demo});
await call('Mutate',{op:'createChat',chatId:c,spaceId:s,config:{harness:'mock',model:null,reasoning:null,sandbox:'workspace-write'}});
const tree=await call('GetWorkingTree',{spaceId:s}).catch(e=>({err:e.message}));console.log('tree',JSON.stringify(tree).slice(0,400));
if(tree.revision){const act=await call('RunWorkingTreeAction',{spaceId:s,expectedRevision:tree.revision,action:{kind:'stageAll'}}).catch(e=>({err:e.message}));console.log('stageAll',JSON.stringify(act).slice(0,160),'| git:',git('status','--porcelain').trim().replace(/\n/g,', '));
console.log('stale revision',JSON.stringify(await call('RunWorkingTreeAction',{spaceId:s,expectedRevision:tree.revision,action:{kind:'unstageAll'}}).catch(e=>({err:e.message}))).slice(0,200),'| git:',git('status','--porcelain').trim().replace(/\n/g,', '))}
let stuck=0,ok=0;for(let n=0;n<rounds&&!ended;n++){await call('QueueMessage',{chatId:c,text:'turn '+n}).catch(e=>console.log('queue',e.message));await sleep(20+n*7%260);await call('QueueMessage',{chatId:c,text:'steer '+n,steerNow:true}).catch(e=>console.log('steer',e.message));
let last=0,quiet=Date.now();for(;;){const st=JSON.stringify(status[c]);if(st!==last){last=st;quiet=Date.now()}if(/idle|complete|done|unread/i.test(st||'')&&Date.now()-quiet>700){ok++;break}if(Date.now()-quiet>9000){stuck++;console.log('STUCK round',n,st);break}await sleep(30)}if(stuck>2)break}
console.log('rounds settled',ok,'stuck',stuck,'last status',JSON.stringify(status[c]));
const t=Date.now();if(!ended){eng.kill('SIGTERM');for(let i=0;i<150&&!ended;i++)await sleep(100)}console.log('shutdown',ended?ended.at-t+' ms':'DID NOT EXIT');process.exit()})().catch(e=>{console.log('ERR',e.message);eng.kill('SIGKILL');process.exit(1)});
