import { DiskNotice, ProjectConflicts } from '../SharingNotices';
import { PolygonDialog } from '../../ui/drawing-dialogs';
import { EyedropperDialog } from '../../ui/eyedropper';
import { PencilPrefsDialog, pencilPrefs, withPencilPrefs } from '../../ui/pencilprefs';
import { t as tr } from '../../i18n';
import { DialogFrame } from '../../ui/dialog-frame';
import { PdfCommentsAlert } from '../../features/pdfcomments/panel';
import { LinkFileDialog } from '../../ui/linkxmp';
import { DocumentPresetsDialog, NewDocumentNotice } from '../../ui/newdoc';
import '../../features/preferences/preferences.css';
import { SpellCheckDialog } from '../../features/spelling/spell-check-dialog';
import { cleanUserDictionaries, openUserDictionary, spellOptions } from '../../features/spelling/spelling';
import { formatLength, parseLength } from '../../inspect';
import { IdmlExportDialog, ImportDialog, documentPath, LockBanner, openNewProject } from '../../project';
import { fileName } from '../../ui/docview';
import { CornerOptionsDialog, cornerTargets } from '../../ui/corners';
import { blendTargets } from '../../ui/effects';
import { EffectsDialog, GlobalLightDialog } from '../../ui/effectsdialog';
import { LinksPanelOptionsDialog, RelinkExtensionDialog } from '../../ui/linkdialogs';
import { CellOptionsDialog, CreateTableDialog, GoToRowDialog, InsertDialog, TableOptionsDialog } from '../../ui/tables';
import { TextFindDialog } from '../../ui/textfind';
import { QuickApply } from '../../ui/quickapply';
import { VariablesDialog } from '../../ui/variables';
import { Icon } from '../../ui/icons';
import { PopupMenu } from '../../ui/menu';
import { findItem } from '../../ui/overlay';
import { InkManagerDialog } from '../../ui/inkmanager';
import { LimitsDialog } from '../../ui/limits';
import { CredentialStoreTestDialog } from '../../features/datamerge/db/CredentialStoreTestDialog';
import { ProofSetupDialog } from '../../ui/proofsetup';
import { ParagraphDecorationsDialog } from '../../ui/paragraph-decorations';
import { DropCapsDialog } from '../../ui/drop-caps';
import { contextItems, Opening, Unsaved, About, Shortcuts, Presentation } from '../shared';
import type { AppLayoutContext } from '../../App';
import { runPresentationKey } from '../../ui/presentationkeys';

export function WorkspaceOverlays({ context }: { context: AppLayoutContext }) {
  const {
    commands, setWsMenu, workspaces, setPolygonDialog, setEyedropperDialog, setPencilDialog,
    editable, selection, updateSettings, settingsRef, flash, info, setPresenting, doc, rows, vp,
    store, setSelection, current, pdfComments, settings, linkMenu, dock, units, textActions,
    tableActions, presentationBackground, setContextMenu, editState, runEdit, afterEdit, placement,
    setImportSource, project, open, status, error, contextMenu, wsMenu, stage, pageEditing,
    guideEditing, layerEditing, overrideLock, importSource, loadProject, openDoc, newDocNotice,
    presets, setNewDocNotice, pdfImport, spellOpen, spellHandoff, textSelection, setTextReveal,
    setSpellOpen, setSpellHandoff, proof, polygonDialog, eyedropperDialog, pencilDialog,
    presetsOpen, setPresetsOpen, idmlExport, setIdmlExport, presenting, colorMenu, libraryMenu,
    bookMenu, databaseSource, paragraphDecorationsOpen, ctx, setParagraphDecorationsOpen,
    dropCapsOpen, setDropCapsOpen, dialog, setDialog, unsaved, save, setUnsaved, findOpen,
    setFindOpen, textFindSession, glyphFind, quickApplyOpen, textFormatting, setQuickApplyOpen,
    selectedIds, typeAids, characterLines, paragraphOptions, grepStyles, storyPanel, listOptions,
    numberingLists, storyEditor, lightDialog, setLightDialog, tableDialog, setTableDialog,
    tableSel, fxDialog, setFxDialog, dragging, setStatus,
  } = context;
  return (
    <>
      {contextMenu && (
        <PopupMenu items={contextItems(contextMenu.kind)} commands={commands} anchor={new DOMRect(contextMenu.x, contextMenu.y - 2, 0, 0)} onClose={() => setContextMenu(null)} />
      )}
      {wsMenu && (
        <PopupMenu items={[{ cmd: 'window.workspaceFolio' }, { cmd: 'window.workspaceClassic' }, ...workspaces.entries, { sep: true }, { cmd: 'window.resetWorkspace' }, { cmd: 'id.window.workspace.newWorkspace' }, { cmd: 'id.window.workspace.deleteWorkspace' }]} commands={commands} anchor={wsMenu} onClose={() => setWsMenu(null)} />
      )}
      {status === 'opening' && <Opening stage={stage} />}
      {context.recoveryDialog}
      {context.conflictDialog}
      {doc?.folio && <DiskNotice key={doc.path} reload={context.revert} />}
      {project && <ProjectConflicts key={project.info.root + context.projectOpened} tree={project.tree} />}
      {pageEditing.dialog}
      {guideEditing.dialog}
      {workspaces.dialogs}
      {layerEditing.dialog}
      {doc?.folio && <LockBanner lock={doc.folio.lock} onOverride={overrideLock} />}
      {importSource !== null && (
        <ImportDialog
          source={importSource}
          current={project?.info ?? null}
          roots={settings.linkRoots}
          onClose={() => setImportSource(null)}
          onDone={async (folio, p) => { setImportSource(null); await loadProject(p.root); open(folio); }}
          onReadOnly={doc?.path === importSource ? undefined : () => { const f = importSource; setImportSource(null); openDoc(f); }}
        />
      )}
      {newDocNotice && !project && (
        <NewDocumentNotice onClose={() => setNewDocNotice(false)} openProject={() => commands['file.openProject'].run?.()} newProject={openNewProject} />
      )}
      <PdfCommentsAlert alert={pdfComments.alert} answer={pdfImport.answer} />
      {spellOpen && doc && <SpellCheckDialog key={spellHandoff?.n ?? 0} handoff={spellHandoff?.handoff ?? null} selection={textSelection} revision={`${editState.history.undo.length}/${editState.history.redo.length}/${editState.undo ?? ''}`} options={spellOptions(settings.preferences)} userDictionaries={cleanUserDictionaries(settings.userDictionaries)}
        saveUserDictionaries={next => updateSettings({ userDictionaries: next })} edit={runEdit} reveal={m => setTextReveal({ ...m })}
        openUserDictionary={() => void openUserDictionary(flash)} close={() => { setSpellOpen(false); setSpellHandoff(null); }} />}
      {proof.dialog && <ProofSetupDialog setup={proof.setup} documentCmyk={doc?.color?.cmyk?.name ?? null} apply={proof.apply} onClose={proof.closeDialog} />}
      {polygonDialog && <PolygonDialog close={() => setPolygonDialog(false)} />}
      {eyedropperDialog && <EyedropperDialog close={() => setEyedropperDialog(false)} />}
      {pencilDialog && <PencilPrefsDialog value={pencilPrefs(settings.preferences)} onSave={v => updateSettings({ preferences: withPencilPrefs(settingsRef.current.preferences, v) })} onClose={() => setPencilDialog(false)} />}
      {presetsOpen && <DocumentPresetsDialog presets={presets} changed={() => void updateSettings({}).catch(e => flash(String(e)))} onClose={() => setPresetsOpen(false)} />}
      {idmlExport && doc?.folio && <IdmlExportDialog folio={doc.folio} onClose={() => setIdmlExport(false)} />}
      {presenting && doc && <Presentation doc={doc} rows={rows} start={current} background={presentationBackground} onKey={e => runPresentationKey(e, commands)} onExit={(p) => { setPresenting(false); vp.scrollToPage(p, false); }} />}
      {placement.dialog}
      {colorMenu.node}
      {libraryMenu.dialog}
      {bookMenu.dialog}
      {databaseSource.dialog}
      {paragraphDecorationsOpen&&<ParagraphDecorationsDialog ctx={ctx} mode={paragraphDecorationsOpen} close={()=>setParagraphDecorationsOpen(false)}/>}
      {dropCapsOpen&&<DropCapsDialog ctx={ctx} close={()=>setDropCapsOpen(false)}/>}
      {dialog === 'about' && <About onClose={() => setDialog(null)} />}
      {unsaved && (
        <Unsaved
          name={doc ? fileName(doc.path) : ''}
          onSave={async () => { const ok = await save(); unsaved.resolve(!!ok); setUnsaved(null); }}
          onDiscard={async () => { unsaved.resolve(await context.discardCurrent()); setUnsaved(null); }}
          onCancel={() => { unsaved.resolve(false); setUnsaved(null); }}
        />
      )}
      {findOpen&&<TextFindDialog selection={textSelection} edit={runEdit} reveal={m=>setTextReveal({...m})} close={()=>setFindOpen(false)} session={textFindSession.session} remember={textFindSession.remember} glyph={glyphFind}/>}
      {quickApplyOpen&&<QuickApply commands={commands} text={textFormatting} close={()=>setQuickApplyOpen(false)}
        objectStyle={editable&&!textSelection&&selection.length>0&&selection.every(e=>{const item=findItem(store.peek(e.page),e.id)?.item;return !e.content&&item&&!item.locked&&item.kind!=='group';})
          ?style=>void runEdit(tr('개체 스타일 적용'),[{op:'applyObjectStyle',ids:selectedIds(),style,clear:false}]):undefined}/>}
      {typeAids.dialog}
      {characterLines.dialog}
      {paragraphOptions.dialog}
      {grepStyles.dialog}
      {storyPanel.dialog}
      {listOptions.dialog}
      {numberingLists.dialog}
      {storyEditor.dialog}
      {dialog === 'shortcuts' && <Shortcuts commands={commands} onClose={() => setDialog(null)} />}
      {dialog === 'limits' && <LimitsDialog onClose={() => setDialog(null)} />}
      {dialog === 'credentialStoreTest' && <CredentialStoreTestDialog onClose={() => setDialog(null)} />}
      {dialog === 'inkManager' && <InkManagerDialog key={info?.inks.map((k) => `${k.name}${k.inkType}${k.convertToProcess}${k.alias}`).join('|')} info={info} edit={runEdit} close={() => setDialog(null)} />}
      {dialog === 'variables' && <VariablesDialog info={info} edit={runEdit} close={() => setDialog(null)}
        insert={editable && textSelection ? (id) => textActions.current?.variable(id) : null} />}
      {lightDialog && <GlobalLightDialog edit={runEdit} close={() => setLightDialog(false)} />}
      {linkMenu.optionsOpen && <LinksPanelOptionsDialog columns={linkMenu.columns} apply={linkMenu.setColumns} close={linkMenu.closeOptions} thumbnails={linkMenu.thumbnails} setThumbnails={linkMenu.setThumbnails} />}
      {linkMenu.fileDialog && <LinkFileDialog kind={linkMenu.fileDialog.kind} link={linkMenu.fileDialog.link} close={linkMenu.closeFileDialog} />}
      {linkMenu.extDialog && <RelinkExtensionDialog link={linkMenu.extDialog} apply={linkMenu.applyExt} close={linkMenu.closeExt} />}
      {/* the app dialogs (New Project, Language): no document needed; the frame shows the engine's, then what they made is opened or read */}
      <DialogFrame projectRoot={project?.info.root} scope="app" units={units} done={(name, result) => {
        if (name === 'newProject') open((result as { project: { root: string } }).project.root);
        // a new document is made and imported into the project: open it (the project explorer reads the folder again)
        if (name === 'newIssue' && project) { const made = (result as {path?: string}).path; if (made) open(documentPath(project.info.root, made)); }
        if (name === 'newDocument') { const made = (result as { result?: { path?: string } }).result?.path; if (made) open(made); }
        // a document preset saved (New Document's Save Preset, the preset editor): the menu and lists read the settings again
        if ((result as { type?: string }).type === 'documentPresets') void updateSettings({}).catch(e => flash(String(e)));
        // New Book / New Library: the file is made, its window opens; or the window to open an existing one
        const files = name === 'newBook' ? bookMenu : name === 'newLibrary' ? libraryMenu : null;
        if (files) { if ((result as { screen?: string }).screen === 'openExisting') files.openExisting(); else files.made(result as Record<string, unknown>); }
        // Language and Preferences saved app settings: they are read again (theme, scale, tools and the rest follow them)
        // (User Dictionary, Color Settings, Flattener Presets and Shortcuts too: the spelling marks, colour, flattening and keys read the saved settings)
        if (name === 'language' || name === 'preferences' || name === 'user' || name === 'userDictionary' || name === 'colorSettings' || name === 'flattenerPresets' || name === 'shortcuts' || name === 'printPresets') return updateSettings({}).catch(e => flash(String(e)));
      }} />
      {doc && <DialogFrame projectRoot={project?.info.root} path={doc.path} units={units} done={(name, result) => {
        // File ▸ Export PDF's and File ▸ Package's "show preflight": the Preflight panel
        if ((name === 'pdfExport' || name === 'package') && (result as { screen?: string }).screen === 'showPreflight') { dock.show('preflight', false); return; }
        return name === 'preferences' ? updateSettings({}).catch(e => flash(String(e))) : undefined;
      }} applied={r => { afterEdit(r); if(r.created?.length) setSelection(r.created.map(id=>({id,page:selection[0]?.page??current,content:false}))); }} />}
      {tableDialog?.kind === 'create' && textSelection && <CreateTableDialog text={textSelection} edit={runEdit} close={() => setTableDialog(null)} />}
      {tableDialog?.kind === 'insert' && tableSel && <InsertDialog sel={tableSel} what={tableDialog.what} edit={runEdit} close={() => setTableDialog(null)} />}
      {tableDialog?.kind === 'table' && tableSel && <TableOptionsDialog sel={tableSel} info={info} start={tableDialog.tab ?? 'setup'} edit={runEdit} close={() => setTableDialog(null)} />}
      {tableDialog?.kind === 'goToRow' && tableSel && <GoToRowDialog sel={tableSel} close={() => setTableDialog(null)}
        go={(r) => tableActions.current?.select([0, r], [tableSel.info.columns.length - 1, r])} />}
      {tableDialog?.kind === 'cell' && tableSel && (
        <CellOptionsDialog sel={tableSel} info={info} start={tableDialog.tab} edit={runEdit} close={() => setTableDialog(null)}
          format={(pt) => formatLength(pt, units.horizontal)} parse={(text) => parseLength(text, units.horizontal)} />
      )}
      {fxDialog && blendTargets(selection, (pg) => store.peek(pg)).length > 0 && (
        <EffectsDialog targets={blendTargets(selection, (pg) => store.peek(pg))} info={info} start={fxDialog.page} startLevel={fxDialog.level} edit={runEdit} close={() => setFxDialog(null)}
          format={(pt) => formatLength(pt, units.horizontal)} parse={(text) => parseLength(text, units.horizontal)} />
      )}
      {dialog === 'corners' && cornerTargets(selection, (pg) => store.peek(pg)).length > 0 && (
        <CornerOptionsDialog targets={cornerTargets(selection, (pg) => store.peek(pg))} edit={runEdit} close={() => setDialog(null)}
          format={(pt) => formatLength(pt, units.horizontal)} parse={(text) => parseLength(text, units.horizontal)} />
      )}
      {dragging && (
        <div className="overlay drop">
          <div className="card"><b>{tr('여기에 놓으면 엽니다')}</b><p>{tr('.folio · INDD · INDT · IDML (원본은 읽기만 합니다)')}</p></div>
        </div>
      )}
      {status === 'error' && (
        <div className="overlay" onClick={() => setStatus(doc ? 'ready' : 'idle')} onKeyDown={(e) => { if (e.key === 'Escape') setStatus(doc ? 'ready' : 'idle'); }}>
          <div className="card error" role="alertdialog" aria-labelledby="open-error-title" aria-describedby="open-error-detail" onClick={(e) => e.stopPropagation()}>
            <h2 id="open-error-title"><Icon name="warning" size={16} />{tr('열지 못했습니다')}</h2>
            <p className="error-detail" id="open-error-detail">{error}</p>
            <p className="error-lead">{tr('파일이 그 자리에 있는지, 형식(.folio · INDD · INDT · IDML)이 맞는지 확인한 뒤 다시 여세요.')}</p>
            <div className="actions"><button className="primary" autoFocus onClick={() => setStatus(doc ? 'ready' : 'idle')}>{tr('닫기')}</button></div>
          </div>
        </div>
      )}
    </>
  );
}
