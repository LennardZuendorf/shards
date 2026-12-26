#!/usr/bin/env node
/** Build native per-host plugins without installation or trust. Node 24.15+. */
import * as fs from 'node:fs';
import * as path from 'node:path';
import {createHash} from 'node:crypto';
import {fileURLToPath} from 'node:url';
type Options={source:string;output:string;host:'claude'|'codex';binary:string;marketplace?:boolean;config?:string;agent?:string;vault?:string};
function noSymlinks(input:string):string {
 const absolute=path.resolve(input);let item=absolute;
 for(;;) {try {if(fs.lstatSync(item).isSymbolicLink())throw Error('symlink path refused: '+item);}catch(e:any){if(e.code!=='ENOENT')throw e;}const parent=path.dirname(item);if(parent===item)break;item=parent;}
 return absolute;
}
function regular(input:string):Buffer {
 const file=noSymlinks(input);if(!fs.lstatSync(file).isFile())throw Error('package input must be a regular file: '+file);return fs.readFileSync(file);
}
function shellQuote(value:string):string {return "'"+value.replace(/'/g,"'\\''")+"'";}
function nativeTarget(data:Buffer):{os:string;arch:string} {
 // Accept only executable native formats and known CPU identities, never scripts.
 if(data.length>=32 && (data.readUInt32LE(0)===0xfeedfacf || data.readUInt32BE(0)===0xfeedfacf)) {
  const read=data.readUInt32LE(0)===0xfeedfacf?(offset:number)=>data.readUInt32LE(offset):(offset:number)=>data.readUInt32BE(offset);
  if(read(12)!==2)throw Error('native binary must be a Mach-O executable');
  const arch=read(4)===0x0100000c?'aarch64':read(4)===0x01000007?'x86_64':null;
  if(!arch)throw Error('unsupported native architecture');return {os:'darwin',arch};
 }
 if(data.length>=64 && data.subarray(0,4).equals(Buffer.from([127,69,76,70]))) {
  if(data[4]!==2 || ![1,2].includes(data[5]))throw Error('unsupported ELF class or byte order');
  const read=data[5]===1?(offset:number)=>data.readUInt16LE(offset):(offset:number)=>data.readUInt16BE(offset);
  if(![2,3].includes(read(16)))throw Error('native binary must be an ELF executable');
  const arch=read(18)===183?'aarch64':read(18)===62?'x86_64':null;
  if(!arch)throw Error('unsupported native architecture');return {os:'linux',arch};
 }
 throw Error('unsupported native executable format');
}
export function packagePlugin(options:Options):string[] {
 const {host}=options;if(!['claude','codex'].includes(host))throw Error('host must be claude or codex');
 const bound=[options.config,options.agent,options.vault];
 if(bound.some(x=>x!==undefined) && (!options.marketplace||bound.some(x=>x===undefined))) {
  throw Error('--config, --agent and --vault must be provided together with --marketplace');
 }
 let config:string|undefined, vault:string|undefined;
 if(options.config!==undefined) {
  if(!path.isAbsolute(options.config)||!options.agent?.trim()||!options.vault||!path.isAbsolute(options.vault)) {
   throw Error('--config and --vault must be absolute and --agent must be nonempty');
  }
  config=fs.realpathSync(options.config);
  vault=fs.realpathSync(options.vault);
  if(!fs.statSync(config).isFile())throw Error('--config must be an existing regular file');
  if(!fs.statSync(vault).isDirectory())throw Error('--vault must be an existing directory');
 }
 const source=noSymlinks(options.source),output=noSymlinks(options.output),binary=noSymlinks(options.binary);
 if(fs.existsSync(output)||!fs.statSync(path.dirname(output)).isDirectory())throw Error('output must be absent and its parent must exist: '+output);
 const binaryData=regular(binary);if((fs.statSync(binary).mode&0o111)===0)throw Error('native binary must be executable');
 const target=nativeTarget(binaryData);
 const daemonPath = path.join(path.dirname(binary), 'shards-daemon');
 const daemonData = regular(daemonPath);
 if ((fs.statSync(daemonPath).mode & 0o111) === 0) throw Error('shards-daemon must be executable');
 const daemonTarget = nativeTarget(daemonData);
 if (daemonTarget.os !== target.os || daemonTarget.arch !== target.arch) throw Error('shards-daemon target must match the harness');
 const inputs=new Map<string,Buffer>();inputs.set('bin/shards-harness',binaryData);
 inputs.set('bin/shards-daemon', daemonData);
 inputs.set('native-target.json',Buffer.from(JSON.stringify({...target,sha256:createHash('sha256').update(binaryData).digest('hex'),daemon_sha256:createHash('sha256').update(daemonData).digest('hex')},null,2)+'\n'));
 for(const name of ['shards','using-shards']) {const relative=`skills/${name}/SKILL.md`;inputs.set(relative,regular(path.join(source,relative)));}
 const bytes=regular(path.join(source,'.claude-plugin/plugin.json'));const manifest=JSON.parse(bytes.toString('utf8'));
 const managed=JSON.parse(regular(fileURLToPath(new URL('../plugins/shards/plugin.json',import.meta.url))).toString('utf8'));
 if(managed?.name!=='shards'||typeof managed?.version!=='string'||manifest?.name!=='shards'||manifest?.version!==managed.version)throw Error('preserve the Shards '+managed?.version+' package identity');
 if(host==='claude')inputs.set('.claude-plugin/plugin.json',bytes);
 else inputs.set('.codex-plugin/plugin.json',Buffer.from(JSON.stringify({...manifest,hooks:'./hooks/codex.json',mcpServers:'./mcp.json',skills:'./skills/'},null,2)+'\n'));
 // The source plugin runs `shards-mcp` from PATH and loads no hooks. The guarded build
 // runs the bundled harness instead and puts the hooks where each host looks for them.
 const mcpFile=host==='claude'?'.mcp.json':'mcp.json';
 const mcp=JSON.parse(regular(path.join(source,mcpFile)).toString('utf8'));
 const server=mcp?.mcpServers?.shards;
 if(!server || typeof server!=='object' || Array.isArray(server) ||
    (server.type!==undefined && server.type!=='stdio') ||
    typeof server.command!=='string' || !server.command.trim() ||
    !Array.isArray(server.args) || !server.args.every((arg:unknown)=>typeof arg==='string') ||
    (server.env!==undefined && (!server.env || typeof server.env!=='object' || Array.isArray(server.env)))) {
  throw Error('invalid Shards MCP stdio server');
 }
 // Codex 0.177.4 does not expand PLUGIN_ROOT for this legacy native command.
 server.command=options.marketplace && host==='codex'?path.join(output,'plugins/shards/bin/shards-harness')
  :(host==='claude'?'${CLAUDE_PLUGIN_ROOT}':'${PLUGIN_ROOT}')+'/bin/shards-harness';
 server.args=['--mcp'];
 if(config!==undefined)server.env={...server.env,SHARDS_CONFIG_PATH:config,SHARDS_AGENT:options.agent,SHARDS_VAULT:vault};
 inputs.set(mcpFile,Buffer.from(JSON.stringify(mcp,null,2)+'\n'));
 const hookFile=host==='claude'?'hooks.json':'codex.json';
 let hookData=regular(path.join(source,'guard',hookFile));
 const parsed=JSON.parse(hookData.toString('utf8'));
 if(config!==undefined) {
  if(!parsed?.hooks || typeof parsed.hooks!=='object' || Array.isArray(parsed.hooks))throw Error('invalid hooks');
  for(const groups of Object.values(parsed.hooks)) {
   if(!Array.isArray(groups))throw Error('invalid hook groups');
   for(const group of groups) {
    if(!Array.isArray(group?.hooks))throw Error('invalid hook group');
    for(const hook of group.hooks) {
     if(hook?.type!=='command'||typeof hook.command!=='string'||!hook.command.trim())throw Error('invalid hook command');
     if(hook.args!==undefined || (hook.shell!==undefined && hook.shell!=='sh' && hook.shell!=='bash'))throw Error('unsupported bound hook execution');
     hook.command=`SHARDS_CONFIG_PATH=${shellQuote(config)} SHARDS_AGENT=${shellQuote(options.agent!)} SHARDS_VAULT=${shellQuote(vault!)} ${hook.command}`;
    }
   }
  }
  hookData=Buffer.from(JSON.stringify(parsed,null,2)+'\n');
 }
 inputs.set('hooks/'+hookFile,hookData);
 if(options.marketplace) {
  const files=[...inputs];
  inputs.clear();
  for(const [relative,data] of files)inputs.set('plugins/shards/'+relative,data);
  const catalog=host==='claude'
   ? {name:'shards-local',owner:{name:'Lennard Zundorf'},plugins:[{name:'shards',source:'./plugins/shards'}]}
   : {name:'shards-local',interface:{displayName:'Shards Local'},plugins:[{name:'shards',source:{source:'local',path:'./plugins/shards'},policy:{installation:'AVAILABLE',authentication:'ON_INSTALL'},category:'Productivity'}]};
  inputs.set(host==='claude'?'.claude-plugin/marketplace.json':'.agents/plugins/marketplace.json',Buffer.from(JSON.stringify(catalog,null,2)+'\n'));
 }
 // Every read/validation precedes exclusive output creation.
 fs.mkdirSync(output,{mode:0o755});
 try {
  const executablePrefix=options.marketplace?'plugins/shards/bin/':'bin/';
  for(const [relative,data] of [...inputs].sort(([a],[b])=>a<b?-1:a>b?1:0)) {
   const destination=path.join(output,relative);
   fs.mkdirSync(path.dirname(destination),{recursive:true});
   const mode=relative.startsWith(executablePrefix)?0o755:0o644;
   const fd=fs.openSync(destination,'wx',mode);
   try {fs.writeFileSync(fd,data);fs.fchmodSync(fd,mode);}finally{fs.closeSync(fd);}
  }
 }
 catch(error){fs.rmSync(output,{recursive:true,force:true});throw error;}
 return [...inputs.keys()].sort();
}
if(process.argv[1] && path.resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
 try {
  const options:Record<string,string>={source:path.resolve(path.dirname(fileURLToPath(import.meta.url)),'../plugins/shards')};
  let marketplace=false;
  for(let i=2;i<process.argv.length;i++){const key=process.argv[i];if(key==='--marketplace'){if(marketplace)throw Error('duplicate --marketplace');marketplace=true;continue;}if(!['--host','--source','--output','--binary','--config','--agent','--vault'].includes(key)||!process.argv[i+1]||process.argv[i+1].startsWith('--')||options[key.slice(2)] && key!=='--source')throw Error('expected --host claude|codex --output DIR --binary EXECUTABLE [--source DIR] [--marketplace [--config ABSOLUTE --agent ID --vault ABSOLUTE]]');options[key.slice(2)]=process.argv[++i];}
  if(!options.host||!options.output||!options.binary)throw Error('--host, --output and --binary are required');
  const files=packagePlugin({...options,marketplace} as Options);console.log(JSON.stringify({host:options.host,output:path.resolve(options.output),files}));
 }catch(error){console.error('plugin packaging failed: '+(error as Error).message);process.exitCode=1;}
}
