import assert from 'node:assert/strict'
import test from 'node:test'
import {fileURLToPath} from 'node:url'
import {createServer} from 'vite'
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'@playwright/test')

test('host composer selects, pastes, drops, removes and submits DSH receipt attachments',async()=>{
 const server=await createServer({root:fileURLToPath(new URL('../',import.meta.url)),configFile:fileURLToPath(new URL('../vite.config.ts',import.meta.url)),server:{port:0,host:'127.0.0.1'},plugins:[{name:'attachment-test',configureServer(server){server.middlewares.use(async(req,res,next)=>{
  if(req.url!=='/agent/attachment-test')return next()
  const html=await server.transformIndexHtml(req.url,`<!doctype html><meta charset="utf-8"><div id="root"></div><script type="module">
import React from 'react';import {createRoot} from 'react-dom/client';
import {Composer} from '/agent/src/components/Composer.tsx';import {HostRuntimeProvider} from '/agent/src/host/runtime.tsx';import {api} from '/agent/src/api.ts';
const ctx={agentApi:{commands:async()=>({commands:[]})}};
async function submit(prompt,mode,files){try{const content=[];for(const f of files.files){const r=await api.upload('test-task',f,files.signal,p=>files.onProgress('上传 '+p+'%'));content.push({type:'file',receiptId:r.receiptId});}await api.prompt('test-task',prompt,{content,requestId:files.requestId});return true;}catch(e){window.lastSubmitError=e.message;return false;}}
const root=createRoot(document.getElementById('root'));window.render=(running=false)=>root.render(React.createElement(HostRuntimeProvider,{runtime:ctx},React.createElement(Composer,{variant:'hero',disabled:false,running,onSubmit:submit,note:undefined})));window.render();
</script>`);res.setHeader('Content-Type','text/html');res.end(html)
 })}}]})
 let browser
 try{
  await server.listen();const origin=server.resolvedUrls.local[0];browser=await chromium.launch({headless:true,...(process.env.PLAYWRIGHT_EXECUTABLE_PATH?{executablePath:process.env.PLAYWRIGHT_EXECUTABLE_PATH}:{})});const page=await browser.newPage();page.setDefaultTimeout(15000);const errors=[];page.on('pageerror',e=>errors.push(String(e)))
  const uploads=[],prompts=[],slow=[];let fail=false
  await page.route('**/api/session/uploadFileBinary?*',async route=>{const req=route.request();assert.equal(req.headers()['content-type'],'application/octet-stream');const url=new URL(req.url());assert.equal(url.searchParams.get('sessionId'),'test-task');uploads.push({name:url.searchParams.get('name'),bytes:req.postDataBuffer()});if(url.searchParams.get('name')==='cancel.txt'){slow.push(route);return;}await route.fulfill({json:{ok:true,value:{receiptId:'receipt-'+uploads.length,file:{attachmentId:'sha256:test',name:uploads.at(-1).name,bytes:uploads.at(-1).bytes.length}}}})})
  await page.route('**/agent/tasks/test-task/messages',async route=>{prompts.push(route.request().postDataJSON());await route.fulfill({status:fail?500:202,json:fail?{error:'test rejection'}:{task_id:'test-task'}})})
  await page.goto(origin+'attachment-test');const input=page.locator('textarea');const send=page.getByRole('button',{name:'发送消息',exact:true})
  let fallback=0
  await page.route('**/agent/clipboard-*',async route=>{fallback++;await route.fulfill({status:204})})
  const paste=items=>input.evaluate((el,items)=>{
    const data=new DataTransfer()
    for(const [type,value] of Object.entries(items)) {
      if(type==='file')data.items.add(new File(['abc'],value))
      else data.setData(type,value)
    }
    return el.dispatchEvent(new ClipboardEvent('paste',{clipboardData:data,bubbles:true,cancelable:true}))
  },items)
  await input.fill('前后')
  await input.evaluate(el=>el.setSelectionRange(1,1))
  const url='https://example.org/path'
  assert.equal(await paste({'text/plain':url,'text/uri-list':url}),true)
  assert.equal(await paste({'text/uri-list':url}),false)
  assert.equal(await input.inputValue(),'前'+url+'后')
  await input.fill('')
  await paste({'text/html':'<p>第一行</p><p>第二行</p>'})
  assert.equal(await input.inputValue(),'第一行\n第二行')
  await input.fill('')
  await paste({'text/uri-list':'file:///example.docx'})
  await page.getByText(/只收到了文件路径/).waitFor()
  await page.evaluate(()=>window.render(true))
  await page.waitForTimeout(100)
  await paste({file:'test.docx'})
  await page.getByText(/附件已暂存/).waitFor()
  await page.evaluate(()=>window.render(false))
  await page.getByRole('button',{name:'移除 test.docx'}).click()
  // Switch to a text source after attaching files, with no extra click in the textarea.
  const phrase='按原文整理附件\n列出三项区别'
  const copy=async()=>{
    await page.evaluate(text=>{
      const source=document.createElement('textarea')
      const previous=document.activeElement
      document.body.append(source)
      source.value=text
      source.select()
      if(!document.execCommand('copy'))throw Error('copy failed')
      source.remove()
      previous.focus()
    },phrase)
  }
  await input.focus()
  await input.evaluate(el=>{
    const data=new DataTransfer()
    for(const name of ['one.docx','two.pdf','three.xlsx'])data.items.add(new File(['sample'],name))
    el.dispatchEvent(new ClipboardEvent('paste',{clipboardData:data,bubbles:true,cancelable:true}))
  })
  await copy()
  await page.getByText('two.pdf',{exact:true}).click()
  await page.keyboard.press('Control+v')
  assert.equal(await input.inputValue(),phrase)
  assert.equal(await page.locator('[aria-label="待发送附件"] button').count(),3)
  await page.getByRole('button',{name:'移除 two.pdf'}).click()
  await page.keyboard.press('Control+v')
  assert.equal(await input.inputValue(),phrase.repeat(2))
  await input.fill('')
  for(const name of ['one.docx','three.xlsx'])await page.getByRole('button',{name:'移除 '+name}).click()
  const [picker]=await Promise.all([page.waitForEvent('filechooser'),page.getByRole('button',{name:'添加附件',exact:true}).click()])
  await picker.setFiles([{name:'note.txt',mimeType:'text/plain',buffer:Buffer.from('sample')}])
  await page.keyboard.press('Control+v')
  assert.equal(await input.inputValue(),phrase)
  await page.getByRole('button',{name:'移除 note.txt'}).click()
  await input.fill('')
  assert.equal(fallback,0)
  await page.getByLabel('上传附件').setInputFiles({name:'brief.md',mimeType:'text/markdown',buffer:Buffer.from('# 素材')});await page.getByRole('button',{name:'移除 brief.md'}).click();assert.equal(await send.isDisabled(),true)
  const image=await input.evaluate(el=>{const c=document.createElement('canvas');c.width=12;c.height=8;c.getContext('2d').fillRect(0,0,12,8);const data=c.toDataURL().split(',')[1];const d=new DataTransfer();d.items.add(new File([Uint8Array.from(atob(data),x=>x.charCodeAt(0))],'paste.png',{type:'image/png'}));el.dispatchEvent(new ClipboardEvent('paste',{clipboardData:d,bubbles:true,cancelable:true}));return data})
  await page.getByRole('img',{name:'paste.png'}).waitFor();await send.click();await page.getByRole('button',{name:'移除 paste.png'}).waitFor({state:'hidden'});assert.deepEqual(uploads[0].bytes,Buffer.from(image,'base64'));assert.equal(prompts[0].prompt,'');assert.equal(prompts[0].content[0].receiptId,'receipt-1')
  await input.evaluate(el=>{const d=new DataTransfer();d.items.add(new File(['需求说明'],'drop.txt',{type:'text/plain'}));el.dispatchEvent(new DragEvent('drop',{dataTransfer:d,bubbles:true,cancelable:true}))});await page.getByRole('button',{name:'移除 drop.txt'}).waitFor();await input.fill('根据文档');fail=true;await send.click();await page.waitForFunction(()=>window.lastSubmitError==='test rejection');await page.getByRole('button',{name:'移除 drop.txt'}).waitFor();assert.equal(await input.inputValue(),'根据文档');fail=false;await page.locator('button[aria-label="发送消息"]:not(:disabled)').click();await page.getByRole('button',{name:'移除 drop.txt'}).waitFor({state:'hidden'});assert.equal(prompts[1].requestId,prompts[2].requestId);
  await page.getByLabel('上传附件').setInputFiles({name:'cancel.txt',mimeType:'text/plain',buffer:Buffer.from('取消上传不提交模型')});await send.click();await page.getByRole('button',{name:'取消上传',exact:true}).click();await page.waitForFunction(()=>window.lastSubmitError==='上传已取消');await page.getByRole('button',{name:'移除 cancel.txt'}).waitFor();assert.equal(prompts.length,3,'Cancelled uploads never submit a prompt');for(const route of slow)await route.abort().catch(()=>{});assert.deepEqual(errors,[])
 }finally{if(browser)await browser.close();await server.close()}
})
