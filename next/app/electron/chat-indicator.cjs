const {app, BrowserWindow, ipcMain, Notification, nativeImage} = require('electron');

// Each editor owns its window badge. The Dock combines background editors.
function installChatIndicator(){
  const windows=new Map();
  function update(){
    let total=0;
    for(const [w,state] of windows){
      if(w.isDestroyed())continue;
      const count=w.isFocused()?0:state.count;
      total+=count;
      if(process.platform==='win32')w.setOverlayIcon(count && state.icon?state.icon:null,count?String(count):'');
    }
    if(process.platform!=='win32')app.setBadgeCount(total);
  }
  ipcMain.handle('folio:chat-indicator',(event,count,title,body,png)=>{
    const w=BrowserWindow.fromWebContents(event.sender);
    if(!w || !Number.isSafeInteger(count) || count<0)return;
    if(!windows.has(w)){
      w.on('focus',update);w.on('blur',update);
      w.once('closed',()=>{windows.delete(w);update();});
    }
    const icon=typeof png==='string' && png.length<8000 && png.startsWith('data:image/png;base64,')?nativeImage.createFromDataURL(png):null;
    windows.set(w,{count,icon});update();
    if(!w.isFocused() && typeof title==='string' && typeof body==='string' && Notification.isSupported() && !process.env.FOLIO_TEST_STEPS)
      new Notification({title:title.slice(0,150),body:body.slice(0,256)}).show();
  });
}
module.exports={installChatIndicator};
