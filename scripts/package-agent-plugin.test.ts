import {test} from 'node:test';
import type {TestContext} from 'node:test';
import {tmpdir} from 'node:os';
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import {createHash} from 'node:crypto';
import {spawnSync} from 'node:child_process';
import {packagePlugin} from './package-agent-plugin.ts';
const source=path.resolve('plugins/shards');
const releaseVersion=JSON.parse(fs.readFileSync(path.join(source,'plugin.json'),'utf8')).version;
function setup(t:TestContext) {
 const root=fs.mkdtempSync(path.join(fs.realpathSync(tmpdir()),'shards-package-'));t.after(()=>fs.rmSync(root,{recursive:true,force:true}));
 const binary=path.join(root,'shards-harness');const data=Buffer.alloc(32);data.writeUInt32LE(0xfeedfacf,0);data.writeUInt32LE(0x0100000c,4);data.writeUInt32LE(2,12);fs.writeFileSync(binary,data,{mode:0o755});fs.copyFileSync(binary,path.join(root,'shards-daemon'));return {root,binary};
}
test('source plugin runs shards-mcp from PATH and auto-loads no hooks',()=>{
 for(const [file,extra] of [['.mcp.json',{}],['mcp.json',{type:'stdio'}]] as const)
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(source,file),'utf8')).mcpServers.shards,{command:'shards-mcp',args:[],...extra});
 assert.ok(!fs.existsSync(path.join(source,'hooks')));
 const codex=JSON.parse(fs.readFileSync(path.join(source,'.codex-plugin/plugin.json'),'utf8'));
 assert.equal(codex.name,'shards');assert.equal(codex.version,releaseVersion);assert.equal(codex.mcpServers,'./mcp.json');assert.equal(codex.skills,'./skills/');assert.equal(codex.hooks,undefined);
});
test('per-host legacy layouts ship native executable, verified metadata and two skills',t=>{
 const {root,binary}=setup(t);
 for(const host of ['claude','codex'] as const) {
  const out=path.join(root,host);packagePlugin({source,output:out,host,binary});
  const manifest=JSON.parse(fs.readFileSync(path.join(out,`.${host}-plugin/plugin.json`),'utf8'));
  assert.equal(manifest.name,'shards');assert.equal(manifest.version,releaseVersion);assert.ok(!fs.existsSync(path.join(out,'plugin.json')));
  assert.deepEqual(fs.readdirSync(path.join(out,'skills')).sort(),['shards','using-shards']);assert.ok(!fs.existsSync(path.join(out,'scripts')));
  assert.equal(fs.statSync(path.join(out,'bin/shards-harness')).mode&0o777,0o755);
  assert.equal(fs.statSync(path.join(out,'bin/shards-daemon')).mode&0o777,0o755);
  const metadata=JSON.parse(fs.readFileSync(path.join(out,'native-target.json'),'utf8'));assert.equal(metadata.os,'darwin');assert.equal(metadata.arch,'aarch64');assert.equal(metadata.sha256,createHash('sha256').update(fs.readFileSync(binary)).digest('hex'));
  const mcp=JSON.parse(fs.readFileSync(path.join(out,host==='claude'?'.mcp.json':'mcp.json'),'utf8')).mcpServers.shards;
  assert.equal(mcp.command,host==='claude'?'${CLAUDE_PLUGIN_ROOT}/bin/shards-harness':'${PLUGIN_ROOT}/bin/shards-harness');assert.deepEqual(mcp.args,['--mcp']);
  assert.ok(!fs.existsSync(path.join(out,host==='claude'?'.codex-plugin':'.claude-plugin')));
  assert.deepEqual(fs.readdirSync(path.join(out,'hooks')),[host==='claude'?'hooks.json':'codex.json']);
  assert.ok(!fs.existsSync(path.join(out,'guard')));
 }
});
test('deterministic artifacts and exclusive output',t=>{
 const {root,binary}=setup(t);const a=path.join(root,'a'),b=path.join(root,'b');
 const files=packagePlugin({source,output:a,host:'codex',binary});packagePlugin({source,output:b,host:'codex',binary});
 for(const file of files)assert.deepEqual(fs.readFileSync(path.join(a,file)),fs.readFileSync(path.join(b,file)));
 assert.throws(()=>packagePlugin({source,output:a,host:'codex',binary}),/absent/);
});
test('invalid binaries fail before output creation',t=>{
 const {root,binary}=setup(t);
 for(const mutation of ['missing','symlink','script','wrong-arch','not-executable','not-executable-type']) {
  const candidate=path.join(root,mutation);const data=fs.readFileSync(binary);
  if(mutation==='symlink')fs.symlinkSync(binary,candidate);
  else if(mutation!=='missing') {if(mutation==='wrong-arch')data.writeUInt32LE(99,4);if(mutation==='not-executable-type')data.writeUInt32LE(6,12);fs.writeFileSync(candidate,mutation==='script'?'#!/bin/sh\n':data,{mode:mutation==='not-executable'?0o644:0o755});}
  const output=path.join(root,'out-'+mutation);assert.throws(()=>packagePlugin({source,output,host:'claude',binary:candidate}));assert.ok(!fs.existsSync(output));
 }
});
test('symlinked input and output ancestors and missing inputs fail without partial output',t=>{
 const {root,binary}=setup(t);const copy=path.join(root,'source');fs.cpSync(source,copy,{recursive:true});
 const skill=path.join(copy,'skills/shards/SKILL.md');fs.unlinkSync(skill);fs.symlinkSync(path.join(source,'skills/shards/SKILL.md'),skill);
 assert.throws(()=>packagePlugin({source:copy,output:path.join(root,'bad'),host:'claude',binary}),/symlink/);assert.ok(!fs.existsSync(path.join(root,'bad')));
 const alias=path.join(root,'alias');fs.symlinkSync(root,alias);assert.throws(()=>packagePlugin({source,output:path.join(alias,'escape'),host:'codex',binary}),/symlink/);
 fs.unlinkSync(skill);assert.throws(()=>packagePlugin({source:copy,output:path.join(root,'missing'),host:'claude',binary}));assert.ok(!fs.existsSync(path.join(root,'missing')));
});
test('package identity cannot change and malformed JSON fails before output',t=>{
 const {root,binary}=setup(t);const copy=path.join(root,'identity-source');fs.cpSync(source,copy,{recursive:true});const manifest=path.join(copy,'.claude-plugin/plugin.json');
 for(const text of [JSON.stringify({name:'other',version:releaseVersion}),JSON.stringify({name:'shards',version:releaseVersion==='0.0.0'?'0.0.1':'0.0.0'}),'[]','invalid']) {
  fs.writeFileSync(manifest,text);const output=path.join(root,'identity');assert.throws(()=>packagePlugin({source:copy,output,host:'codex',binary}));assert.ok(!fs.existsSync(output));
 }
});
test('ELF target comes from binary headers rather than packaging machine',t=>{
 const {root,binary}=setup(t);const data=Buffer.alloc(64);Buffer.from([127,69,76,70,2,1]).copy(data);data.writeUInt16LE(3,16);data.writeUInt16LE(62,18);fs.writeFileSync(binary,data);
 const output=path.join(root,'linux');assert.throws(()=>packagePlugin({source,output,host:'codex',binary}),/target/);fs.copyFileSync(binary,path.join(root,'shards-daemon'));
packagePlugin({source,output,host:'codex',binary});const meta=JSON.parse(fs.readFileSync(path.join(output,'native-target.json'),'utf8'));assert.equal(meta.os,'linux');assert.equal(meta.arch,'x86_64');
});
test('CLI requires binary and creates concrete reviewable native artifact',t=>{
 const {root,binary}=setup(t);const output=path.join(root,'cli');const script=path.resolve('scripts/package-agent-plugin.ts');
 const missing=spawnSync(process.execPath,[script,'--host','codex','--output',output],{encoding:'utf8'});assert.equal(missing.status,1);assert.match(missing.stderr,/--binary are required/);assert.ok(!fs.existsSync(output));
 const result=spawnSync(process.execPath,[script,'--host','codex','--output',output,'--binary',binary],{encoding:'utf8'});assert.equal(result.status,0,result.stderr);assert.equal(JSON.parse(result.stdout).host,'codex');assert.ok(fs.existsSync(path.join(output,'bin/shards-harness')));
});
test('prepared release packages both native hosts with synchronized plugin versions',t=>{
 const {root,binary}=setup(t),repo=path.join(root,'release');
 for(const relative of ['Cargo.toml','Cargo.lock','crates/shards-host/Cargo.toml','apps/desktop/src-tauri/Cargo.toml','apps/desktop/package.json','apps/desktop/src-tauri/tauri.conf.json','scripts/package.json','scripts/package-agent-plugin.ts','scripts/release/version.mjs','scripts/release/common.mjs']) {
  const destination=path.join(repo,relative);fs.mkdirSync(path.dirname(destination),{recursive:true});fs.copyFileSync(path.resolve(relative),destination);
 }
 fs.cpSync(source,path.join(repo,'plugins/shards'),{recursive:true});
 const prepared=spawnSync(process.execPath,[path.join(repo,'scripts/release/version.mjs'),'prepare','0.3.0'],{encoding:'utf8'});
 assert.equal(prepared.status,0,prepared.stderr);
 for(const relative of ['plugin.json','.claude-plugin/plugin.json','.codex-plugin/plugin.json'])assert.equal(JSON.parse(fs.readFileSync(path.join(repo,'plugins/shards',relative),'utf8')).version,'0.3.0');
 for(const host of ['claude','codex']) {
  const output=path.join(root,'prepared-'+host);
  const result=spawnSync(process.execPath,[path.join(repo,'scripts/package-agent-plugin.ts'),'--host',host,'--output',output,'--binary',binary],{encoding:'utf8'});
  assert.equal(result.status,0,result.stderr);
  assert.equal(JSON.parse(fs.readFileSync(path.join(output,`.${host}-plugin/plugin.json`),'utf8')).version,'0.3.0');
 }
});
test('marketplace packages bind copied MCP environment and retain native plugin identity',t=>{
 const {root,binary}=setup(t);const config=path.join(root,'config.toml');fs.writeFileSync(config,'');
 for(const host of ['claude','codex'] as const) {
  const output=path.join(root,host);const files=packagePlugin({source,output,host,binary,marketplace:true,config,agent:'agent-one',vault:root});
  const catalog=JSON.parse(fs.readFileSync(path.join(output,host==='claude'?'.claude-plugin/marketplace.json':'.agents/plugins/marketplace.json'),'utf8'));
  assert.equal(catalog.name,'shards-local');assert.equal(host==='claude'?catalog.plugins[0].source:catalog.plugins[0].source.path,'./plugins/shards');
  const plugin=path.join(output,'plugins/shards');assert.equal(JSON.parse(fs.readFileSync(path.join(plugin,`.${host}-plugin/plugin.json`),'utf8')).version,releaseVersion);
  const mcp=JSON.parse(fs.readFileSync(path.join(plugin,host==='claude'?'.mcp.json':'mcp.json'),'utf8')).mcpServers.shards;
  assert.equal(mcp.command,host==='codex'?path.join(plugin,'bin/shards-harness'):'${CLAUDE_PLUGIN_ROOT}/bin/shards-harness');
  assert.deepEqual(mcp.env,{SHARDS_CONFIG_PATH:config,SHARDS_AGENT:'agent-one',SHARDS_VAULT:root});
  assert.equal(fs.statSync(path.join(plugin,'bin/shards-daemon')).mode&0o777,0o755);
  assert.equal(fs.statSync(path.join(plugin,'bin/shards-harness')).mode&0o777,0o755);assert.equal(fs.readdirSync(path.join(plugin,'skills')).length,2);assert.ok(files.includes('plugins/shards/bin/shards-harness'));
 }
 assert.equal(JSON.parse(fs.readFileSync(path.join(source,'.mcp.json'),'utf8')).mcpServers.shards.env,undefined);
});
test('bound marketplace validation fails before output creation',t=>{
 const {root,binary}=setup(t),config=path.join(root,'config.toml');fs.writeFileSync(config,'');
 for(const extra of [{marketplace:true,config},{config,agent:'a',vault:root},{marketplace:true,config:'relative',agent:'a',vault:root},{marketplace:true,config,agent:' ',vault:root},{marketplace:true,config,agent:'a',vault:path.join(root,'missing')}]) {
  const output=path.join(root,'out');assert.throws(()=>packagePlugin({source,output,host:'claude',binary,...extra}));assert.ok(!fs.existsSync(output));
 }
});
test('marketplace CLI accepts flag and explicit binding',t=>{
 const {root,binary}=setup(t),config=path.join(root,'config.toml'),output=path.join(root,'cli-marketplace');fs.writeFileSync(config,'');
 const result=spawnSync(process.execPath,[path.resolve('scripts/package-agent-plugin.ts'),'--host','codex','--output',output,'--binary',binary,'--marketplace','--config',config,'--agent','test','--vault',root],{encoding:'utf8'});
 assert.equal(result.status,0,result.stderr);assert.ok(fs.existsSync(path.join(output,'.agents/plugins/marketplace.json')));
});
test('unbound Codex marketplace also uses its absolute native command',t=>{
 const {root,binary}=setup(t),output=path.join(root,'unbound');
 packagePlugin({source,output,host:'codex',binary,marketplace:true});
 const server=JSON.parse(fs.readFileSync(path.join(output,'plugins/shards/mcp.json'),'utf8')).mcpServers.shards;
 assert.equal(server.command,path.join(output,'plugins/shards/bin/shards-harness'));
});
test('bound user paths accept symlinks and store canonical paths',t=>{
 const {root,binary}=setup(t);const config=path.join(root,'config.toml'),vault=path.join(root,'vault');
 fs.writeFileSync(config,'');fs.mkdirSync(vault);const configLink=path.join(root,'config-link'),vaultLink=path.join(root,'vault-link');
 fs.symlinkSync(config,configLink);fs.symlinkSync(vault,vaultLink);
 const output=path.join(root,'linked');packagePlugin({source,output,host:'codex',binary,marketplace:true,config:configLink,vault:vaultLink,agent:'test'});
 const env=JSON.parse(fs.readFileSync(path.join(output,'plugins/shards/mcp.json'),'utf8')).mcpServers.shards.env;
 assert.equal(env.SHARDS_CONFIG_PATH,fs.realpathSync(config));assert.equal(env.SHARDS_VAULT,fs.realpathSync(vault));
});
test('bound packages reject malformed MCP stdio servers before output creation',t=>{
 const {root,binary}=setup(t);const config=path.join(root,'config.toml');fs.writeFileSync(config,'');
 const copy=path.join(root,'source');fs.cpSync(source,copy,{recursive:true});
 for(const host of ['claude','codex'] as const) {
  const file=path.join(copy,host==='claude'?'.mcp.json':'mcp.json');
  for(const server of [[],null,{}, {command:'x',args:[],type:'http'}, {command:'',args:[]}, {command:'x',args:'--mcp'}, {command:'x',args:[1]}, {command:'x',args:[],env:[]}]) {
   fs.writeFileSync(file,JSON.stringify({mcpServers:{shards:server}}));const output=path.join(root,'bad');
   assert.throws(()=>packagePlugin({source:copy,output,host,binary,marketplace:true,config,vault:root,agent:'test'}),/invalid Shards MCP stdio server/);
   assert.ok(!fs.existsSync(output));
  }
 }
});
test('bound hooks override inherited environment with literal values for both hosts',t=>{
 const {root,binary}=setup(t);const vault=path.join(root,"vault '$()"),config=path.join(root,"config '$().toml"),agent="agent'$(touch sentinel)";
 fs.mkdirSync(vault);fs.writeFileSync(config,'');
 for(const host of ['claude','codex'] as const) {
  const output=path.join(root,host);packagePlugin({source,output,host,binary,marketplace:true,config,vault,agent});
  const shim=path.join(root,`plugin root '${host}`);fs.mkdirSync(path.join(shim,'bin'),{recursive:true});
  fs.writeFileSync(path.join(shim,'bin/shards-harness'),'#!/bin/sh\n/usr/bin/env\nprintf "HOOK_ARGS=%s %s\\n" "$1" "$2"\n',{mode:0o755});
  const hook=JSON.parse(fs.readFileSync(path.join(output,'plugins/shards/hooks',host==='claude'?'hooks.json':'codex.json'),'utf8')).hooks;
  for(const groups of Object.values(hook) as any[])for(const group of groups)for(const entry of group.hooks) {
   const result=spawnSync('/bin/sh',['-c',entry.command],{cwd:root,env:{...process.env,PLUGIN_ROOT:shim,CLAUDE_PLUGIN_ROOT:shim,SHARDS_AGENT:'wrong',SHARDS_VAULT:'wrong',SHARDS_CONFIG_PATH:'wrong'},encoding:'utf8'});
   assert.ok(result.stdout.includes(`HOOK_ARGS=--host ${host}\n`));
   assert.equal(result.status,0,result.stderr);assert.ok(result.stdout.includes(`SHARDS_AGENT=${agent}\n`));assert.ok(result.stdout.includes(`SHARDS_VAULT=${fs.realpathSync(vault)}\n`));assert.ok(result.stdout.includes(`SHARDS_CONFIG_PATH=${fs.realpathSync(config)}\n`));assert.ok(!fs.existsSync(path.join(root,'sentinel')));
  }
 }
});
test('bound hooks reject unsupported execution fields',t=>{
 const {root,binary}=setup(t),config=path.join(root,'config');fs.writeFileSync(config,'');
 const copy=path.join(root,'source');fs.cpSync(source,copy,{recursive:true});
 for(const field of [{args:['x']},{shell:'powershell'}]) {
  const file=path.join(copy,'guard/hooks.json');const hooks=JSON.parse(fs.readFileSync(path.join(source,'guard/hooks.json'),'utf8'));Object.assign(hooks.hooks.SessionStart[0].hooks[0],field);fs.writeFileSync(file,JSON.stringify(hooks));
  const output=path.join(root,'bad');assert.throws(()=>packagePlugin({source:copy,output,host:'claude',binary,marketplace:true,config,vault:root,agent:'test'}),/unsupported bound hook execution/);assert.ok(!fs.existsSync(output));
 }
});
