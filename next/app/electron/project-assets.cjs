const { BrowserWindow, dialog, nativeImage, shell } = require('electron');
const fs = require('node:fs/promises');
const path = require('node:path');

async function localFile(root, rel) {
  if (typeof rel !== 'string' || rel.startsWith('@') || /[:\\]/.test(rel) || rel.split('/').some(s => !s || s === '..' || s.startsWith('.'))) throw Error('Invalid asset path');
  const base = await fs.realpath(root);
  if (!(await fs.lstat(path.join(base, 'folio.project'))).isFile()) throw Error('Invalid project');
  let file = base;
  for (const part of rel.split('/')) {
    file = path.join(file, part);
    if ((await fs.lstat(file)).isSymbolicLink()) throw Error('Linked path');
  }
  const real = await fs.realpath(file);
  const inside = path.relative(base, real);
  if (inside.startsWith('..' + path.sep) || path.isAbsolute(inside) || !(await fs.lstat(real)).isFile()) throw Error('Invalid asset');
  return real;
}

exports.install = ({ipcMain, request, ctxOf, tr}) => {
  ipcMain.handle('folio:asset-location', async (e, message, detail, buttons) => {
    const result = await dialog.showMessageBox(BrowserWindow.fromWebContents(e.sender), {
      type: 'question', message, detail, buttons, defaultId: 0, cancelId: buttons.length - 1,
      noLink: true
    });
    return result.response;
  });
  ipcMain.handle('folio:asset-thumbnail', async (_e, root, rel) => {
    if (!/\.(svg|png|jpe?g|webp|tiff?|gif|bmp)$/i.test(rel)) return null;
    try {
      const file = await localFile(root, rel);
      if (/\.svg$/i.test(file) && (await fs.stat(file)).size <= 1024 * 1024) {
        return 'data:image/svg+xml;base64,' + (await fs.readFile(file)).toString('base64');
      }
      const pic = await nativeImage.createThumbnailFromPath(file, {width:48, height:48});
      return pic.isEmpty() ? null : pic.toDataURL();
    } catch { return null; }
  });
  ipcMain.handle('folio:asset-trash', async (e, root, rel) => {
    const file = await localFile(root, rel);
    const answer = await dialog.showMessageBox(BrowserWindow.fromWebContents(e.sender), {
      type:'question', message:tr('trashAsset'), detail:rel, buttons:[tr('cancelTrash'), tr('trash')], defaultId:0, cancelId:0
    });
    if (answer.response !== 1) return false;
    const ctx = ctxOf(e.sender);
    const {header} = await request({cmd:'projectAssetTrashCheck', path:root, file:rel}, ctx);
    if (!header.ok) throw Error(header.error);
    try {
      if (await localFile(root, rel) !== file) throw Error('Asset path changed');
      await shell.trashItem(file);
      return true;
    } finally {
      await request({cmd:'projectAssetTrashCheck', release:header.lease}, ctx);
    }
  });
};
