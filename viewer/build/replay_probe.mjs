#!/usr/bin/env node
// RC2-27. Drive exactly the exported file via the pinned, isolated launcher.
// No reference pose is read from the HTML. The independent named-link samples
// travel in the CLI/MCP envelope and never enter the renderer.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { DEFAULT_REPO_ROOT, launch } from './browser.mjs';

const [directory, plant = 'none', ...cases] = process.argv.slice(2);
assert(directory && cases.length && cases.every(n => ['cart','quad','compare','geometry'].includes(n)));
assert(['none','swapped-poses'].includes(plant));
const dir = path.resolve(directory);
const root = process.env.E2E_REPO_ROOT || DEFAULT_REPO_ROOT;
const browser = process.env.FROB_REPLAY_BROWSER || 'chromium';
const profile = fs.mkdtempSync(path.join(dir, 'replay-profile-'));
const session = await launch(browser, {
  network: 'off', runnerMode: 'off', repoRoot: root,
  lockPath: path.join(root, 'tools/browsers.lock'), profileDir: profile,
  ndjsonPath: path.join(dir, 'browser.ndjson'), timeoutMs: 90000,
});

function hash(input) {
  return execFileSync('b3sum',['--no-names'],{input,encoding:'utf8'}).trim();
}

function files(name) {
  const file = path.join(dir, name+'.html');
  const envelope = JSON.parse(fs.readFileSync(path.join(dir, name+'.json'), 'utf8'));
  const result = envelope.result;
  const html = fs.readFileSync(file, 'utf8');
  const digest = execFileSync('b3sum', ['--no-names', file], {encoding:'utf8'}).trim();
  assert.equal(digest, result.blake3);
  assert.equal(Buffer.byteLength(html), result.bytes);
  assert.equal(result.sizes.page_bytes + result.sizes.data_bytes, result.bytes);
  assert(result.bytes <= result.cap_bytes && result.cap_bytes <= 15000000);
  assert(result.sizes.page_bytes <= 600000);
  const prefix = '<script type="application/json" id="frob-header">';
  const start = html.indexOf(prefix) + prefix.length;
  const end = html.indexOf('</script>', start);
  assert(start >= prefix.length && end > start);
  const raw = html.slice(start,end);
  assert.equal(Buffer.byteLength(raw), result.sizes.header_bytes);
  assert.equal(hash(raw),result.header_blake3);
  const tail='<!-- frob-header-digest: '+result.header_blake3+' -->';
  assert(html.endsWith(tail));
  assert(!raw.includes('<'));
  const packet = JSON.parse(raw);
  assert.equal(packet.schema, result.format);
  assert.equal(packet.form,'referee-contact');
  assert.equal(packet.runs.length, name==='compare' ? 2 : 1);
  assert.deepEqual(packet.runs.map(r => r.header), result.runs);
  assert.equal(result.runs.length, result.pose_checks.length);
  assert.deepEqual(packet.blocks,result.blocks);
  assert.equal(packet.blocks.length,packet.runs.length*2);
  const blocks=[];
  let cursor=end+'</script>'.length,encoded=0;
  for (const [index,info] of packet.blocks.entries()) {
    const tag='<script type="application/octet-stream;base64" id="frob-block-'+index+'">';
    assert(html.startsWith(tag,cursor));
    const from=cursor+tag.length, to=html.indexOf('</script>',from);
    assert(to>from);
    const body=html.slice(from,to), block=Buffer.from(body,'base64');
    assert.equal(info.run_index,Math.floor(index/2));
    assert.equal(body,block.toString('base64'));
    assert.equal(body.length,info.encoded_bytes);
    assert.equal(info.bytes,block.length);
    assert.equal(hash(block),info.blake3);
    const run=packet.runs[info.run_index];
    if (index%2===0) {
      assert.equal(info.kind,'affine-f32-le');
      assert.equal(info.bytes,48*run.links.length*run.header.frame_count);
    } else {
      assert.equal(info.kind,'contact-json');
      const rows=JSON.parse(block.toString('utf8'));
      assert.equal(rows.length,run.header.frame_count);
      for (const mark of run.named_ticks) assert.equal(rows[mark.frame][0],mark.tick);
    }
    blocks.push({block,from,to});
    encoded+=body.length;
    cursor=to+'</script>'.length;
  }
  assert.equal(result.sizes.encoded_bytes,encoded);
  assert.equal(result.sizes.data_bytes,Buffer.byteLength(html.slice(start-prefix.length,cursor)+tail));
  for (const source of [result, packet, packet.authorization, ...result.runs]) {
    for (const key of ['execution_authorized','hardware_safety_signoff','sim_to_real_certified']) {
      assert.equal(source[key], false);
    }
  }
  if (plant !== 'swapped-poses') return {file, result};
  // Only change the copy being opened. Swap all frames so the test does not
  // depend on which of the twenty sample indices the run id selected.
  const {block,from,to}=blocks[0];
  const stride=packet.runs[0].links.length*48;
  assert(stride>=96);
  for (let i=0;i<block.length;i+=stride) {
    const first=Buffer.from(block.subarray(i,i+48));
    block.copy(block,i,i+48,i+96);
    first.copy(block,i+48);
  }
  // Keep the copy internally consistent. The pose comparison must catch
  // the wrong assignment independently of any file integrity check.
  const edited=raw.replace(packet.blocks[0].blake3,hash(block));
  assert.notEqual(edited,raw);
  const contents=html.slice(0,start)+edited+html.slice(end,from)+block.toString('base64')+
    html.slice(to,-tail.length)+'<!-- frob-header-digest: '+hash(edited)+' -->';
  const copy = path.join(dir, name+'-swapped.html');
  fs.writeFileSync(copy,contents,{flag:'wx'});
  return {file:copy, result};
}

function poseError(observed, reference) {
  assert.equal(observed.length, 7);
  assert.equal(reference.length, 7);
  assert([...observed,...reference].every(Number.isFinite));
  const distance = Math.hypot(...reference.slice(0,3).map((x,i) => x-observed[i]))*1000;
  const a = reference.slice(3), b = observed.slice(3);
  const normA = Math.hypot(...a), normB = Math.hypot(...b);
  assert(Math.abs(1-normA) < 1e-6 && Math.abs(1-normB) < 1e-6);
  const cos = Math.abs(a.reduce((p,x,i) => p+x*b[i],0))/(normA*normB);
  return [distance,2*Math.acos(Math.min(1,cos))*180/Math.PI];
}

async function poseChecks(result) {
  let max_mm = 0, max_deg = 0, frames = 0, poses = 0;
  for (const [i,checks] of result.pose_checks.entries()) {
    assert.equal(checks.length,20);
    assert.equal(new Set(checks.map(c=>c.frame)).size,20);
    for (const expected of checks) {
      assert(Number.isSafeInteger(expected.frame));
      const view = await session.evaluate('frobReplay.frame('+i+','+expected.frame+')');
      const actual = view.runs[i];
      assert.equal(actual.frame,expected.frame);
      assert.equal(actual.tick,expected.tick);
      assert.equal(actual.poses.length,expected.poses.length);
      assert(actual.poses.length>0);
      for (const [j,p] of expected.poses.entries()) {
        const [d,a]=poseError(actual.poses[j],p);
        max_mm=Math.max(max_mm,d); max_deg=Math.max(max_deg,a);
        poses++;
      }
      frames++;
    }
  }
  return {frames, poses, max_mm, max_deg};
}

// A terminal pose can stay on screen for comparison. Contact forces and
// other samples stop at the last recorded tick of each individual run.
async function endOfRecording(runs) {
  const ends=runs.map(h=>h.steps*h.step_s[0]/h.step_s[1]);
  const short=ends[0]<ends[1] ? 0 : 1, long=1-short;
  assert(ends[short]<ends[long],'compare fixture needs different durations');
  const view=await session.evaluate(`(()=>{
    const atEnd=i=>frobReplay.frame(i,[${runs.map(r=>r.frame_count-1)}][i]).runs;
    const before=atEnd(${short})[${short}];
    const after=atEnd(${long});
    const plots=Array.from(document.querySelectorAll('.plot canvas'),c=>c.getAttribute('aria-label'));
    const tags=Array.from(document.querySelectorAll('#tags .key'),t=>t.textContent);
    const rewind=atEnd(${short})[${short}];
    return {before,after,plots,tags,rewind};
  })()`);
  const held=view.after[short], active=view.after[long];
  assert.deepEqual(held.poses,view.before.poses);
  assert.equal(held.tick,runs[short].steps);
  assert.equal(held.arrows.length,0,'contact arrows outlived their recording');
  assert.equal(held.support,null);
  assert(held.ended && held.channels.every(v=>v===null));
  assert(!active.ended && active.tick===runs[long].steps && Array.isArray(active.support));
  assert(view.tags[short].includes('Ended') && !view.tags[long].includes('Ended'));
  const label=(short?'B':'A')+' ended at '+ends[short].toFixed(3)+' s';
  assert(view.plots.length && view.plots.every(text=>text.includes(label)));
  assert(!view.before.ended && Array.isArray(view.before.support));
  assert.deepEqual(view.rewind,view.before);
}

async function screenshot(name,width) {
  const suffix = plant==='none' ? '' : '-'+plant;
  const filename = browser+'-'+name+suffix+'-'+width+'.png';
  const png=await session.screenshot();
  assert.equal(png.subarray(1,4).toString(),'PNG');
  assert.equal(png.readUInt32BE(16),width);
  fs.writeFileSync(path.join(dir,filename),png);
  return filename;
}

async function exercise(name) {
  const {file,result}=files(name);
  const data={bytes:result.bytes,blake3:result.blake3,requests:0,console_errors:0,views:[]};
  for (const [width,height] of [[1430,980],[390,844]]) {
    await session.viewport(width,height);
    await session.open(pathToFileURL(file).href);
    const ready=await session.evaluate(`({
      graphics: window.frobReplay?.graphics,
      ms: window.frobReplay?.firstFrameMs,
      width: innerWidth,
      overflow: document.documentElement.scrollWidth>innerWidth,
      design: document.getElementById('design').textContent,
      details: document.getElementById('identities').textContent,
      injected: !!window.outside,
      textPlots: [...document.querySelectorAll('.plot canvas')].every(p=>p.hasAttribute('aria-label')),
      plots: document.querySelectorAll('.plot').length,
      error: document.getElementById('issue').textContent
    })`);
    assert(ready.graphics && !ready.error && !ready.injected,JSON.stringify(ready));
    assert(Number.isFinite(ready.ms) && ready.ms>0 && ready.plots>0 && ready.textPlots);
    assert(!ready.overflow && ready.width===width,JSON.stringify(ready));
    for (const header of result.runs) {
      const id=header.design;
      assert(ready.design.includes(id.length>19 ? id.slice(0,10)+'…'+id.slice(-5) : id));
      const profile=header.contact_profile;
      for (const detail of [id,header.run,header.world_id,profile.digest,...profile.failing_laws,...profile.defects]) {
        assert(ready.details.includes(detail));
      }
    }
    const seek=await session.evaluate(`(()=>{
      const s=document.getElementById('scrub');
      s.value=String(Number(s.max)/2);
      s.dispatchEvent(new Event('input'));
      return [Number(s.max),Number(s.value),frobReplay.read().time];
    })()`);
    assert(seek[0]>0 && Math.abs(seek[1]-seek[0]/2)<.012 && Math.abs(seek[1]-seek[2])<1e-6);
    const keyboard=await session.evaluate(`(()=>{
      for (const key of ['End','Home','ArrowRight']) {
        document.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
      }
      return frobReplay.read().cursor;
    })()`);
    assert.equal(keyboard,1);
    const checks=await poseChecks(result);
    const header=result.runs[0];
    const final=await session.evaluate('frobReplay.frame(0,'+(header.frame_count-1)+')');
    assert.equal(final.runs[0].tick,header.steps);
    if (name==='quad') {
      const net=[0,0,0];
      for (const c of final.runs[0].arrows) {
        if (c[1]) for (let j=0;j<3;j++) net[j]+=c[j+5];
      }
      assert.deepEqual(net,final.runs[0].support);
      assert(header.weight_n>0 && net[2]>0);
      data.support_error=Math.hypot(...net.map((v,j) => v+header.mass_kg*header.gravity_m_s2[j]))/header.weight_n;
      data.vertical_n=net[2];
    }
    if (name==='compare') {
      for (const side of [false,true]) {
        const split=await session.evaluate(`(()=>{
          document.getElementById('${side?'split':'overlay'}').click();
          return frobReplay.read().split;
        })()`);
        assert.equal(split,side);
        await endOfRecording(result.runs);
      }
    }
    const mid=Math.floor(header.frame_count/2);
    await session.evaluate('frobReplay.frame(0,'+mid+').cursor');
    const pixels=await session.evaluate(`(()=>{
      const c=document.getElementById('stage'),g=c.getContext('webgl2');
      const buf=new Uint8Array(c.width*c.height*4);
      g.readPixels(0,0,c.width,c.height,g.RGBA,g.UNSIGNED_BYTE,buf);
      let n=0;
      for (let i=0;i<buf.length;i+=16) if (Math.abs(buf[i+2]-buf[i])>65) n++;
      return n;
    })()`);
    assert(pixels>30,'no colored robot pixels in the WebGL frame');
    const shot=await screenshot(name,width);
    data.views.push({width,height,first_ms:ready.ms,pixels,screenshot:shot,...checks});
    data.requests+=session.requestLog().length;
    data.console_errors+=session.consoleErrors().length;
    assert.deepEqual(session.requestLog(),[]);
    assert.deepEqual(session.consoleErrors(),[]);
  }
  return data;
}

try {
  const {meta}=session;
  assert(meta.webgl2 && meta.network==='off' && meta.host_isolation!=='unavailable');
  const results={browser,host_isolation:meta.host_isolation,lock_digest:meta.lock_digest};
  for (const name of cases) results[name]=await exercise(name);
  console.log(JSON.stringify(results));
} finally {
  await session.close();
}
