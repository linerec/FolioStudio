import { pencilPrefs } from '../../ui/pencilprefs';
import { t as tr } from '../../i18n';
import { STYLE_OVERRIDES_KEY } from '../../features/view/styleoverrides';
import { DYNAMIC_KEY, cleanUserDictionaries, spellOptions } from '../../features/spelling/spelling';
import { StartScreen, openNewProject, ProjectHome } from '../../project';
import { DocWindow, fileName } from '../../ui/docview';
import { WindowHost } from '../../ui/winhost';
import type { ExplorerActions } from '../../ui/sidebar';
import { sec } from '../shared';
import type { AppLayoutContext } from '../../App';
import { runTableKey } from '../../ui/tablekeys';
import { runPathKey } from '../../ui/pathkeys';
import type { Target } from '../../print';

type Props = {
  context: AppLayoutContext;
  explorer: Pick<ExplorerActions, 'place' | 'placeWhy'>;
  aiMarks: Target[];
};

export function DocumentArea({ context, explorer, aiMarks }: Props) {
  const {
    commands, editable, selection, flash, toolboxPaint, info, strokeFocus, screenMode, doc, wins,
    rows, readOnly, vp, effectiveTool, view, onPainted, sepActive, onInk, onInkLeave, target,
    store, layers, setSelection, selectedPage, setSelectedPage, movePageBy, current, setCurrent,
    guides, edges, hiddenChars, showNotes, pdfComments, settings, contentGrabber, viewMarks,
    anchoredObjects, viewMarksSt, linkBadges, links, linkMenu, dock, showHidden, threads, rulers,
    refPoint, units, rulerOrigin, preflight, preflightBusy, closeDocument, setTool, textActions,
    textReveal, setTextSelection, notes, setTableSel, tableActions, pathFinish, textHistory,
    setContextMenu, zeroPointLocked, setSelectedGuide, editState, pageRev, runEdit, placement,
    threading, note, directOpen, setImportSource, engineBroken, firstPaint, lastRender, project,
    recentProjects, recent, open, status, error,
  } = context;
  return (
    <div className="doc-host"
      // a picture or PDF dragged from the explorer: the place cursor is loaded with it (then a click or a drag puts it down)
      onDragOver={(e) => { if (e.dataTransfer.types.includes('application/x-folio-place') && explorer.place) { e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; } }}
      onDrop={(e) => { const f = e.dataTransfer.getData('application/x-folio-place'); if (f) { e.preventDefault(); if (explorer.place) explorer.place(f); else flash(explorer.placeWhy); } }}>
      {doc ? (
        <WindowHost ws={wins} rows={rows} pane={<DocWindow
          doc={doc}
          readOnly={readOnly}
          rows={rows}
          vp={vp}
          tool={effectiveTool}
          ink={view}
          onPainted={onPainted}
          onInk={sepActive ? onInk : undefined}
          onInkLeave={onInkLeave}
          target={target}
          store={store}
          info={info}
          layers={layers}
          selection={selection}
          setSelection={setSelection}
          selectedPage={selectedPage}
          setSelectedPage={setSelectedPage}
          onPageMove={movePageBy}
          current={current}
          setCurrent={setCurrent}
          screenMode={screenMode}
          guides={guides}
          edges={edges}
          hiddenChars={hiddenChars}
          showNotes={showNotes}
          pdfComments={pdfComments.available && !pdfComments.hidden}
          pdfCommentSelected={pdfComments.selected}
          styleOverrideHighlighter={settings.preferences?.[STYLE_OVERRIDES_KEY]===true}
          dynamicSpelling={{ enabled: settings.preferences?.[DYNAMIC_KEY] === true, options: spellOptions(settings.preferences), userDictionaries: cleanUserDictionaries(settings.userDictionaries), color: settings.preferences?.['spellPreferences.misspelledWordColor'] }}
          contentGrabber={contentGrabber}
          tripleClickSelectsLine={settings.preferences?.['textEditingPreferences.tripleClickSelectsLine'] !== false}
          smartCutAndPaste={settings.preferences?.['textEditingPreferences.smartCutAndPaste'] !== false}
          dragDropText={settings.preferences?.['textEditingPreferences.dragAndDropTextInLayout'] === true}
          showContentGrabber={settings.preferences?.['generalPreferences.showContentGrabber'] !== false}
          pencilPrefs={pencilPrefs(settings.preferences)}
          marks={viewMarks}
          onAnchorOptions={anchoredObjects.open}
          showConveyor={viewMarksSt.conveyor}
          linkBadges={linkBadges}
          onLinkBadge={(owner) => { const row = links?.links.find((l) => l.owner === owner); if (row) linkMenu.select(row); dock.show('links', false); }}
          highlightObjectUnderSelectionTool={settings.preferences?.['generalPreferences.highlightObjectUnderSelectionTool'] !== false}
          showHiddenSpreads={showHidden}
          threads={threads}
          rulers={rulers}
          refPoint={refPoint}
          units={units}
          rulerOrigin={rulerOrigin}
          smart={viewMarksSt.smart}
          preflight={preflight}
          preflightBusy={preflightBusy}
          onPreflight={() => dock.show('preflight', false)}
          onNote={flash}
          onClose={closeDocument}
          onDoubleClickText={() => setTool('type')}
          onExitText={() => setTool('selection')}
          textActions={textActions}
          textReveal={textReveal}
          onTextState={setTextSelection}
          onNoteAt={notes.insertAt}
          onTableState={setTableSel}
          tableActions={tableActions}
          onTableKey={e => runTableKey(e, commands)}
          onPathKey={e => runPathKey(e, commands)}
          pathFinish={pathFinish}
          onTextHistory={textHistory}
          onContextMenu={(at, kind) => setContextMenu({ ...at, kind })}
          zeroPointLocked={zeroPointLocked}
          onGuideSelection={setSelectedGuide}
          editable={editable}
          dirty={editState.dirty}
          aiMarks={aiMarks} pageRev={pageRev}
          onEdit={runEdit}
          placement={placement}
          threading={threading}
          statusExtra={
            <>
              {note && <span className="note" key={note}>{note}</span>}
              {directOpen && (
                <span className="read-only-badge" title={tr('프로젝트 없이 연 문서: 편집·저장은 안 되고 사전 검사·PDF·패키지는 됩니다')}>
                  {tr('읽기 전용 · ')}<button className="link-button" onClick={() => setImportSource(doc.path)}>{tr('프로젝트로 가져오기')}</button>
                </span>
              )}
              {engineBroken && (
                <span className="read-only-badge" title={tr('편집 엔진 안에서 오류가 나서 이 문서의 편집을 멈췄습니다. 문서를 다시 여세요 (저장하지 않은 편집은 안전하게 남길 수 없습니다)')}>{tr('편집 중지 · 문서를 다시 여세요')}</span>
              )}
              {doc.folio?.readOnly && (
                <span className="read-only-badge" title={tr('다른 사용자나 다른 창이 이 문서를 열고 있어 편집·저장은 안 됩니다')}>{tr('읽기 전용 · 다른 곳에서 열려 있음')}</span>
              )}
              {doc.missingFonts.length > 0 && <button className="status-link warn" onClick={() => dock.show('preflight', false)} title={doc.missingFonts.map(([f, s]) => `${f} ${s}`).join('\n')}>{tr('없는 글꼴 {0}', {0: doc.missingFonts.length})}</button>}
              {links && links.summary.missing > 0 && <button className="status-link warn" onClick={() => dock.show('links', false)}>{tr('없는 링크 {0}', {0: links.summary.missing})}</button>}
              {doc.overset > 0 && <span className="warn" title={tr('넘친 기사')}>{tr('넘침 {0}', {0: doc.overset})}</span>}
              <span className="timing" title={tr('열기 {0}초 (변환 {1} · 해석 {2} · 글꼴 {3} · 조판 {4}){5}{6}', {0: sec(doc.timings.totalMs), 1: sec(doc.timings.readerMs), 2: sec(doc.timings.parseMs), 3: sec(doc.timings.fontsMs), 4: sec(doc.timings.layoutMs), 5: firstPaint !== null ? tr(' · 첫 화면 {0}초', {0: sec(firstPaint)}) : '', 6: lastRender !== null ? tr(' · 마지막 그리기 {0}ms', {0: lastRender.toFixed(0)}) : ''})}>{tr('{0}페이지 · {1}', {0: doc.pages.length, 1: fileName(doc.path)})}</span>
            </>
          }
          strokeFocus={strokeFocus}
          toolboxText={toolboxPaint.text}
        />} />
      ) : (
        <section className="docwin empty">
          <div className="doc-tabs" />
          <div className="doc-home">
            {!project ? (
              <StartScreen
                recentProjects={recentProjects}
                recentDocuments={recent}
                onNewProject={openNewProject}
                onOpenProject={async () => { const d = await window.folio.chooseFolder(tr('프로젝트 폴더 열기 (folio.project가 있는 폴더)')); if (d) open(d); }}
                onImport={async (p) => { const f = p ?? (await window.folio.openDialog()); if (f) setImportSource(f); }}
                onOpenRecentProject={(p) => open(p.root)}
              />
            ) : (
              <ProjectHome
                project={project.info}
                onNewDocument={commands['file.new']?.run ? () => commands['file.new'].run?.() : undefined}
                onImport={async () => { const f = await window.folio.openDialog(); if (f) setImportSource(f); }}
              />
            )}
          </div>
          <footer className="doc-status">
            <span>{status === 'error' ? error : project ? `${project.info.name} — ${project.info.root}` : tr('프로젝트를 열거나 InDesign 문서를 여세요 (Ctrl+O)')}</span>
            <span className="doc-status-fill" />
            {note && <span className="note" key={note}>{note}</span>}
          </footer>
        </section>
      )}
    </div>
  );
}
