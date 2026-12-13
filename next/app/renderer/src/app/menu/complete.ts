import type { AppContext } from '../context';
import type { Handlers } from '../../ui/handlers';
import type { Command, Commands } from '../../ui/commands';
import { PANEL_META, type PanelId } from '../../ui/dock';
import { declaredPanelCommands, panelCommand } from '../../ui/panelbus';
import { findItem } from '../../ui/overlay';
import { SPECS } from '../../ui/menudef';
import { t as tr } from '../../i18n';
import { ai, runningLabel } from '../../ai/runtime';
import { askDocument, type Spec } from '../../ai/attachments';
import { applyShortcuts } from '../../features/preferences/shortcuts';
import { NOT_YET, READ_ONLY } from '../menuDefaults';

function registerPanelCommands(h: Handlers, {
  dock, doc, setHistoryScope, pageEditing, textSelection, selection, store, current, allHidden, setAllHidden, flash, workbench,
}: AppContext) {
  // the menu items of the panels that need the panel's own state (ui/panelbus.ts): on while the panel is open and offers them
  for (const id of declaredPanelCommands()) { const o = panelCommand(id); h[id] = o ? { run: () => panelCommand(id)?.run(), checked: o.checked } : {}; }
  for (const id of Object.keys(PANEL_META) as PanelId[]) {
    h[`panel.${id}`] = { run: () => dock.show(id), checked: dock.isOpen(id) };
  }
  h['panel.versionHistory']={label:tr('버전 기록'),checked:dock.isOpen('versionHistory'),run:()=>{setAllHidden(false);setHistoryScope(undefined);dock.show('versionHistory');}};
  for(const target of ['page','object']){
    const page=doc?.pages.find(p=>pageEditing.ids.includes(pageEditing.idOf(p)))?.id;
    const object=selection[0]?.id;
    h['history.show.'+target]={label:tr('버전 기록 보기'),run:doc?.folio&&(target==='page'?page:object)?()=>{
      setHistoryScope({document:doc.folio!.document.id,...(target==='page'?{page}:{object})});
      setAllHidden(false);dock.show('versionHistory',false);
    }:undefined};
  }
  const referenceSelection = (fromCanvas = false) => {
    let specs:Spec[];
    if (!fromCanvas && document.activeElement?.closest('.pp-page')) {
      specs=(doc?.pages??[]).filter(p=>pageEditing.ids.includes(pageEditing.idOf(p))).map(p=>({kind:'page',page:p.index}));
    } else if (textSelection && textSelection.start!==textSelection.end) {
      const {story,start,end}=textSelection;
      specs=[{kind:'text',story,page:selection.find(s=>findItem(store.peek(s.page),s.id)?.item.text?.story===story)?.page??current,
        start:Math.min(start,end),end:Math.max(start,end)}];
    } else specs=selection.map(s=>({kind:'objects',page:s.page,ids:[s.id]}));
    return specs;
  };
  const askSelection=(fromCanvas=false)=>askDocument(referenceSelection(fromCanvas));
  h['collab.addReference']={label:tr('대화에 넣기'),run:()=>{
    const specs=referenceSelection(true);
    window.dispatchEvent(new CustomEvent('folio-team-reference',{detail:specs.length?specs:[{kind:'page',page:current}]}));
  }};
  h['ai.askSelection']={label:tr('AI에게 묻기'),run:()=>askSelection(true)};
  h['panel.ai'] = { run: askSelection, checked: !allHidden && dock.showing('ai') };
  h['ai.showComposer']={run:()=>{
    setAllHidden(false);
    dock.showView('ai');
  }};
  h['ai.settings'] = { run: () => void ai('openDialog',{dialog:'aiSettings',scope:'app'}).catch(e=>flash(String(e))) };
  // in the Folio workspace the project is the sidebar's explorer, not a dock panel: Window ▸ Project shows it and puts the keys in it
  if (workbench.layout === 'folio') {
    // (the explorer view wherever it is docked or floats: it opens, and the keys go to its tree)
    h['panel.project'] = { run: () => { setAllHidden(false); dock.showView('explorer'); window.setTimeout(() => document.querySelector<HTMLElement>('.sb-explorer .ex-tree')?.focus(), 0); }, checked: !allHidden && dock.showing('explorer') };
  }
}

export function completeMenu(h: Handlers, context: AppContext, turnActive: boolean): Commands {
  const { recentProjects, open, presets, newDocument, readOnly, settings } = context;
  registerPanelCommands(h, context);
  recentProjects.forEach((p, i) => { h[`recent.${i}`] = { label: p.name, run: () => open(p.root) }; });
  presets.forEach((p, i) => { h[`docpreset.${i}`] = { label: `${p.name}…`, run: () => newDocument(p.name) }; });
  // A command without a handler is unavailable.
  const all: Commands = {};
  for (const [id, spec] of Object.entries(SPECS)) {
    const x = h[id];
    all[id] = x
      ? ({ label: spec.label, keys: spec.keys, why: readOnly && /^(edit|object|type|table|layout)\./.test(id) && !x.run ? READ_ONLY() : undefined, ...x } as Command)
      : { label: spec.label, keys: spec.keys, why: NOT_YET() };
  }
  for (const [id, x] of Object.entries(h)) if (!all[id]) all[id] = { label: x.label ?? id, ...x } as Command;
  if (turnActive) {
    for (const [id,cmd] of Object.entries(all)) {
      const editing = /^(?:id\.)?(?:object|type|table)\./.test(id) || /^(?:id\.)?edit\.(?:undo|redo|cut|paste|clear|delete|duplicate|stepAndRepeat)/i.test(id);
      const selecting = /(?:select|selection)/i.test(id);
      if ((editing && !selecting) || (!cmd.run && /^(?:id\.)?(?:edit|object|type|table|layout)\./.test(id))) all[id] = {...cmd,run:undefined,why:runningLabel()};
    }
  }
  return applyShortcuts(all, settings.shortcuts);
}
