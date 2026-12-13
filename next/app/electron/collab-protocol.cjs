// Only the invitation dialog consumes these URLs. Never navigate a webContents to one.
function invitationUrl(value) {
  if (typeof value !== 'string' || value.length > 8192 || !value.startsWith('folio://')) return false;
  try {
    const u = new URL(value);
    return !!u.hostname && !u.username && !u.password && !u.search && /^\/s\/[\w-]+$/.test(u.pathname) && u.hash.length > 1;
  } catch { return false; }
}
function installInvitations(app, ipc, getWindow, { platform, argv, isolated }) {
  let pending = argv.find(invitationUrl) || null;
  app.on('open-url', (event, url) => {
    if (!invitationUrl(url)) return;
    event.preventDefault();
    pending = url;
    getWindow()?.webContents.send('folio:event', { event: 'collab.invitation' });
  });
  ipc.handle('folio:take-invitation', event => {
    if (event.sender !== getWindow()?.webContents) return null;
    const url = pending;
    pending = null;
    return url;
  });
  if (app.isPackaged && !isolated && ['win32', 'darwin'].includes(platform)) {
    app.whenReady().then(() => app.setAsDefaultProtocolClient('folio'));
  }
}
module.exports = { installInvitations, invitationUrl };
