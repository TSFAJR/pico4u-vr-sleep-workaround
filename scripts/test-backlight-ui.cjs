// Browser regression harness: real production frontend, explicitly simulated device state.
// Set PLAYWRIGHT_MODULE to an existing Playwright install; does not operate VR hardware.
const {chromium}=require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const assert=require('node:assert/strict');const fs=require('node:fs');
(async()=>{
 const browser=await chromium.launch({headless:true,channel:'msedge'});
 const labels={ 'zh-CN':{settings:'设置',apply:'应用更改',cancel:'取消',enter:'进入睡眠',exit:'退出睡眠',monitor:'自动睡眠检测',duration:'检测时长（5–60 分钟）',restore:'恢复 100% 并关闭控制'}, en:{settings:'Settings',apply:'Apply Changes',cancel:'Cancel',enter:'Enter sleep',exit:'Exit sleep',monitor:'Automatic sleep detection',duration:'Detection duration (5–60 minutes)'},ja:{settings:'設定',apply:'変更を適用',cancel:'キャンセル',enter:'睡眠開始',exit:'睡眠終了',monitor:'自動睡眠検出',duration:'検出時間（5～60 分）'}};
 fs.mkdirSync('.tools/backlight-ui',{recursive:true});
 try {for(const [language,l] of Object.entries(labels)) {
  const context=await browser.newContext({viewport:{width:1120,height:840},deviceScaleFactor:Number(process.env.UI_SCALE || 2),locale:language});const page=await context.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));page.on('dialog',d=>{errors.push('Unexpected native dialog: '+d.message());void d.dismiss()});
  await page.addInitScript(({language})=>{
   localStorage.setItem('i18nextLng',language);localStorage.setItem('theme','system');
   const defaults={wake_enabled:false,wake_seconds:10,wake_count:3,enabled:false,minutes:15,sensitivity:3,controllers:true,rotation:true,confirmation:true,cooldown_minutes:15,physical:0,restore_physical:0.5,software_percent:5,enter_seconds:3,exit_seconds:1,noise_position:0.0005,noise_rotation:0.05};
   let config={ip_address:'192.168.1.20',keep_awake_interval_secs:3,last_connection_mode:'wireless',steamvr_brightness_percent:35,sleep:defaults};
   let vr={revision:0,enabled:true,percent:35,phase:'active',applied_percent:35,error:null};
   let sleep={revision:0,phase:'IDLE',monitoring:false,sleeping:false,busy:false,keep_awake:true,physical_applied:false,software_applied:false,recovery_pending:false,fallback_restore:false,cooldown_secs:0,pending_secs:0,error:null,changed_at:'',reason:'',detection:{generation:1,valid:true,elapsed_secs:420,candidate:false,activity:false,controllers_available:true,presence_available:false,calibration_progress:0,calibration:null,distance_threshold:2.7,rotation_threshold:270,windows:[]}};
   let running=true;const callbacks=new Map(),listeners=new Map();let id=0;window.__calls=[];window.__cursor={x:300,y:200};window.__positions=[];
   window.__demo=()=>({config,sleep,vr});window.__failSave=false;
   const emit=(event,payload)=>{for(const id of listeners.get(event)||[]) callbacks.get(id)?.({event,id,payload});};
   window.__capabilities=(controllers,presence,enabled=true)=>{config.sleep.controllers=enabled;sleep={...sleep,revision:sleep.revision+1,detection:{...sleep.detection,controllers_available:controllers,presence_available:presence}};emit('sleep-status',sleep)};
   window.__backlight=(fallback,verified,pending=false)=>{sleep={...sleep,revision:sleep.revision+1,physical_restore_target:fallback?0.5:0.37,fallback_restore:fallback,physical_restore_verified:verified,physical_auto_mode:false,physical_read_error:fallback?'Simulated read timeout':null,sleeping:!verified&&!pending,recovery_pending:!verified,phase:verified?'PAUSED':pending?'ERROR':'SLEEPING_MANUAL',error:pending?{code:'restore_failed',detail:'Simulated verification mismatch'}:null};emit('sleep-status',sleep)};
   window.__wake=(available,count,sleeping=true)=>{sleep={...sleep,revision:sleep.revision+1,sleeping,phase:sleeping?'SLEEPING_MANUAL':'PAUSED',reason:sleeping?'manual':'controller_wake',wake:{available,count,generation:1,epoch:1,triggered:!sleeping}};emit('sleep-status',sleep)};
   window.__close=()=>emit('tauri://close-requested',{});
   window.__calibration=(reason,progress)=>{sleep={...sleep,revision:sleep.revision+1,reason,detection:{...sleep.detection,calibration_progress:progress}};emit('sleep-status',sleep)};
   window.__sleepError=()=>{sleep={...sleep,revision:sleep.revision+1,phase:'ERROR',error:{code:'restore_failed',detail:'Simulated ADB timeout: reconnect the same headset and retry.'},sleeping:false,recovery_pending:true};emit('sleep-status',sleep)};
   window.__TAURI_INTERNALS__={metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},transformCallback:fn=>{callbacks.set(++id,fn);return id},unregisterCallback:id=>callbacks.delete(id),invoke:async(cmd,args={})=>{
    window.__calls.push(cmd);
    if(cmd==='plugin:window|cursor_position')return {...window.__cursor};
    if(cmd==='plugin:window|set_position'){window.__positions.push(JSON.parse(JSON.stringify(args.value)));return;}
    if(cmd==='plugin:window|outer_position')return {x:100,y:100};
    if(cmd==='plugin:window|scale_factor')return 1;
    if(cmd==='plugin:window|is_maximized')return false;
    if(cmd==='get_config')return structuredClone(config);
    if(cmd==='save_config_cmd'){if(window.__failSave)throw 'disk_write_failed';config=structuredClone(args.config);return;}
    if(cmd==='get_running')return running;
    if(cmd==='start_keep_awake'){running=true;return;}if(cmd==='stop_keep_awake'){running=false;return;}
    if(cmd==='set_debug_mode')return;
    if(cmd==='get_steamvr_status')return {...vr};
    if(cmd==='get_sleep_status')return structuredClone(sleep);
    if(cmd==='set_sleep_monitoring'){sleep={...sleep,revision:sleep.revision+1,monitoring:args.enabled,phase:args.enabled?'MONITORING':'IDLE'};emit('sleep-status',sleep);return;}
    if(cmd==='enter_sleep'){sleep={...sleep,revision:sleep.revision+1,sleeping:true,phase:'SLEEPING_MANUAL',physical_applied:true,software_applied:true,fallback_restore:true,recovery_pending:true};emit('sleep-status',sleep);return;}
    if(cmd==='exit_sleep'){sleep={...sleep,revision:sleep.revision+1,sleeping:false,phase:'PAUSED',error:null,recovery_pending:false};emit('sleep-status',sleep);return;}
    if(cmd==='calibrate_sleep'){window.__calibration(args.enabled?'calibrating':'calibration_cancelled',0);return;}
    if(cmd.startsWith('set_steamvr_')||cmd==='restore_steamvr'||cmd==='retry_steamvr'){vr={...vr,revision:args.request,percent:args.percent??vr.percent,enabled:args.enabled??vr.enabled};if(cmd==='restore_steamvr'){vr.percent=100;vr.enabled=false;}vr.applied_percent=vr.enabled?vr.percent:100;emit('steamvr-brightness-status',vr);return {...vr};}
    if(cmd==='check_connection_status')return {is_usb_connected:false,is_wifi_ip_available:true,wifi_ip:'192.168.1.20',is_adb_tcp_connected:true};
    if(cmd==='try_auto_connect')return args.mode;
    if(cmd==='plugin:event|listen'){listeners.set(args.event,[...(listeners.get(args.event)||[]),args.handler]);return args.handler;}
   }};window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};
  },{language});
  await page.goto(process.env.PREVIEW_URL || 'http://127.0.0.1:4173');await page.waitForTimeout(700);

  const texts={
    'zh-CN':['已保存睡前背光：37%','已恢复睡前背光：37%','未能读取睡前背光，退出时将恢复为 50%。','已按备用值恢复背光：50%','背光恢复未确认，请检查连接后重试恢复。'],
    en:['Saved pre-sleep backlight: 37%','Original backlight restored: 37%','Could not read the original backlight; exit will restore 50%.','Backlight restored to fallback: 50%','Backlight restoration is unconfirmed. Check the connection and retry.'],
    ja:['睡眠前のバックライトを保存：37%','元のバックライトに復元しました：37%','元のバックライトを取得できませんでした。終了時は 50% に復元します。','予備値に復元しました：50%','バックライトの復元を確認できません。接続を確認して再試行してください。']
  }[language];
  for(const [i,fallback,verified,pending] of [[0,false,false,false],[1,false,true,false],[2,true,false,false],[3,true,true,false],[4,false,false,true]]) {
    await page.evaluate(([f,v,p])=>window.__backlight(f,v,p),[fallback,verified,pending]);
    await page.getByText(texts[i],{exact:true}).waitFor();
  }
  for(const width of [1120,400]) { await page.setViewportSize({width,height:700}); for(const theme of ['light','dark']) {
    await page.emulateMedia({colorScheme:theme}); await page.waitForTimeout(150);
    await page.getByRole('alert').scrollIntoViewIfNeeded(); await page.screenshot({path:`.tools/backlight-ui/${language}-${theme}-${width}.png`});
    assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
  }}
  assert.equal(errors.length,0,errors.join('\n'));await context.close();console.log(language+' backlight UI passed');
 }}finally{await browser.close();}
})().catch(e=>{console.error(e);process.exitCode=1});
