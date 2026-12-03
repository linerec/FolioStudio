import { useState, type ReactNode } from 'react';
import { transformDialogFor } from '../../ui/transformtools';
import { t as tr } from '../../i18n';
import { CLASSIC_HIDES, FOLIO_HIDES, type PanelHost, type PanelId } from '../../ui/dock';
import { fileName } from '../../ui/docview';
import { ToolsPanel, toolDef, toolNote, type ToolId, type ToolsLayout } from '../../ui/tools';
import { ToolHelpSection, type ToolHelp } from '../../ui/toolhelpview';
import { helpEntry, isToolHelp, type HelpId } from '../../ui/toolhelp';
import { ExplorerView, ToolboxView } from '../../ui/sidebar';
import type { Commands } from '../../ui/commands';
import type { MenuEntry } from '../../ui/menudef';
import type { AppLayoutContext } from '../../App';
import { createExplorerActions } from './explorerActions';

/** How the tools view lays its buttons out while it floats (a user setting, Tools panel menu; docked, it follows its area's width). */
const TOOLBOX_ARRANGEMENT = 'folio.toolboxArrangement';
type Arrangement = 'grid' | ToolsLayout;
const arrangementOf = (v: unknown): Arrangement => (v === 'SINGLE_COLUMN' || v === 'DOUBLE_COLUMN' || v === 'SINGLE_ROW' ? v : 'grid');
/** The tool help (uix-e1, DESIGN.md § 17): the card at once on a tool (on by default) and the section under the tools view (open by default). */
const INSTANT_TOOL_HELP = 'folio.instantToolHelp';
const TOOL_HELP_OPEN = 'folio.toolHelpOpen';

type PanelOptions = {
  folioLayout: boolean;
  aiRunning: boolean;
  renderAiPanel: () => ReactNode;
};

export function useWorkspacePanels(context: AppLayoutContext, { folioLayout, aiRunning, renderAiPanel }: PanelOptions) {
  const {
    commands, colorPicker, toolLayout, tool, pickTool, setPolygonDialog, setEyedropperDialog,
    setPencilDialog, editable, selection, openTransformDialog, doubleTools, setDoubleTools,
    updateSettings, settingsRef, flash, swatchy, toolboxPaint, selItem, info, strokeFocus,
    setStrokeFocus, formatText, setFormatText, screenMode, setPresenting, setScreenMode, appWins,
    doc, readOnly, settings, dock, editState, project,
    recentProjects, host,
  } = context;
  const [helpRoom, setHelpRoom] = useState(true);
  const classicDefault = dock.state.left?.some(g => g.includes('explorer') && g.includes('ai') && (dock.state.active[g[0]] ?? g[0]) !== 'ai');
  const hide = folioLayout ? FOLIO_HIDES : classicDefault ? new Set<PanelId>([...CLASSIC_HIDES,'ai']) : CLASSIC_HIDES;
  dock.leftOut.current = hide;
  // the tools view floating: the rows or columns a person chose (Tools panel menu), else the grid it has docked
  const arrangement = arrangementOf(settings.preferences?.[TOOLBOX_ARRANGEMENT]);
  const toolboxFloats = dock.where('toolbox')?.place === 'floating';
  const arrange = (value: Arrangement) => {
    void updateSettings({ preferences: { ...settingsRef.current.preferences, [TOOLBOX_ARRANGEMENT]: value } }).then(() => {
      // a floating tools view takes the size its buttons need in the new arrangement (measured once it is drawn)
      window.requestAnimationFrame(() => window.requestAnimationFrame(() => {
        const at = dock.where('toolbox');
        const box = document.querySelector<HTMLElement>('.floating .sb-tools .toolbox');
        const f = at?.place === 'floating' ? dock.state.floating[at.group] : null;
        if (!f || !box) return;
        dock.apply({ op: 'moveFloating', group: at!.group, x: f.x, y: f.y, w: Math.ceil(box.scrollWidth) + 2, h: Math.ceil(box.scrollHeight) + 27, view: { w: window.innerWidth, h: window.innerHeight } });
      }));
    }, (e) => flash(String(e)));
  };
  const toolsPanel = (placement: 'edge' | 'sidebar', own?: { layout: ToolsLayout; onLayout: (v: ToolsLayout) => void }) => (
    <ToolsPanel
      aiRunning={aiRunning} placement={placement}
      tool={tool}
      onTool={pickTool} onToolDoubleClick={tool => {
        if (tool === 'polygon' || tool === 'polygonFrame') { setPolygonDialog(true); return; } if (tool === 'eyedropper') { setEyedropperDialog(true); return; } if (tool === 'pencil') { setPencilDialog(true); return; }
        // InDesign's double clicks on a tool (tools-c1): the Hand tool fits the page in the window, the Zoom tool goes to 100 %, the Measure tool
        // shows the Info panel, the Gradient Swatch tool the Gradient panel, the Gradient Feather tool the Effects window on Gradient Feather
        const run = (id: string) => { const c = commands[id]; if (c?.run && (c.enabled ?? true)) c.run(); };
        if (tool === 'hand') { run('view.fitPage'); return; } if (tool === 'zoom') { run('view.actualSize'); return; }
        if (tool === 'measure') { dock.show('info', false); return; } if (tool === 'gradient') { dock.show('gradient', false); return; }
        if (tool === 'gradientFeather') { run('id.object.effects.gradientFeather'); return; }
        const kind = transformDialogFor(tool); if (editable && kind && selection.length && !selection.some(s => s.content) && (kind !== 'scale' || selection.length === 1)) openTransformDialog({ kind, ids: selection.filter(s => !s.content).map(s => s.id) }); }}
      double={doubleTools}
      onToggleDouble={() => setDoubleTools((v) => !v)}
      layout={own?.layout ?? toolLayout}
      onLayout={own?.onLayout ?? ((value) => void updateSettings({ preferences: { ...settingsRef.current.preferences, 'generalPreferences.toolsPanel': value } }).catch(e => flash(String(e))))}
      fill={{ ...swatchy(toolboxPaint.fill ?? selItem?.fill ?? (selection.length ? undefined : info?.defaultFillStroke?.fill), true), mixed: toolboxPaint.fillMixed }}
      stroke={{ ...swatchy(toolboxPaint.stroke ?? selItem?.stroke ?? (selection.length ? undefined : info?.defaultFillStroke?.stroke), false), mixed: toolboxPaint.strokeMixed }}
      textStyle={toolboxPaint.glyph}
      strokeFocus={strokeFocus}
      onFocusStroke={setStrokeFocus}
      onOpenColorPicker={colorPicker.open}
      onSwap={toolboxPaint.swap} onDefault={toolboxPaint.defaults} onApplyColor={toolboxPaint.applyColor} onApplyGradient={toolboxPaint.applyGradient} onApplyNone={toolboxPaint.applyNone}
      textMode={formatText || toolboxPaint.glyph}
      onTextMode={setFormatText}
      screenMode={screenMode}
      onScreenMode={(m) => (m === 'presentation' ? setPresenting(true) : setScreenMode(m))}
    />
  );
  // what the explorer does with a row: the same commands the menus run
  const projectRoot = project?.info.root ?? null;
  const explorer = createExplorerActions(context, projectRoot);
  // the Folio views are dock panels (uix-d2): the dock draws them where they are, through this host
  const viewCommands: Commands = {
    'toolbox.grid': { label: tr('격자 (떠 있을 때)'), run: () => arrange('grid'), checked: arrangement === 'grid' },
    'toolbox.column': { label: tr('세로 한 줄 (떠 있을 때)'), run: () => arrange('SINGLE_COLUMN'), checked: arrangement === 'SINGLE_COLUMN' },
    'toolbox.double': { label: tr('세로 두 줄 (떠 있을 때)'), run: () => arrange('DOUBLE_COLUMN'), checked: arrangement === 'DOUBLE_COLUMN' },
    'toolbox.row': { label: tr('가로 한 줄 (떠 있을 때)'), run: () => arrange('SINGLE_ROW'), checked: arrangement === 'SINGLE_ROW' },
    'explorer.refresh': { label: tr('새로 고침'), run: projectRoot ? explorer.refresh : undefined },
    'explorer.import': { label: tr('InDesign 문서 가져오기…'), run: () => void explorer.importDoc() },
    'explorer.reveal': { label: /mac/i.test(navigator.platform) ? tr('Finder 에서 보기') : tr('파일 탐색기에서 보기'), run: projectRoot ? () => explorer.reveal(projectRoot) : undefined },
  };
  const viewMenus: Partial<Record<PanelId, MenuEntry[]>> = {
    toolbox: [{ cmd: 'toolbox.grid' }, { cmd: 'toolbox.column' }, { cmd: 'toolbox.double' }, { cmd: 'toolbox.row' }, { sep: true }, { cmd: 'toolbox.instantHelp' }, { cmd: 'toolbox.helpOpen' }],
    explorer: [{ cmd: 'explorer.import' }, { sep: true }, { cmd: 'explorer.reveal' }, { cmd: 'explorer.refresh' }],
  };
  const floatingLayout = toolboxFloats && arrangement !== 'grid' ? arrangement : null;
  // what the tool help says about an item: its name and keys from this keymap (a tool's own letter, a command's keys as the person set them)
  const toolHelp: ToolHelp = {
    instant: settings.preferences?.[INSTANT_TOOL_HELP] !== false,
    describe: (id: HelpId) => {
      const entry = helpEntry(id);
      if (!entry) return null;
      const tool = isToolHelp(id) ? toolDef(id as ToolId) : null;
      const keys = tool ? (tool.key ? [tool.key] : []) : entry.command ? entry.command.flatMap((c) => commands[c]?.keys?.slice(0, 1) ?? []) : entry.keys ?? [];
      return { name: tool?.label ?? entry.name?.() ?? id, keys, summary: entry.summary(), detail: entry.detail(), note: tool ? toolNote(tool.id) : undefined };
    },
  };
  // the section open or folded as the person chose it; never chosen, open when the tools view has room for it under the tools
  const helpChosen = settings.preferences?.[TOOL_HELP_OPEN];
  const helpOpen = typeof helpChosen === 'boolean' ? helpChosen : helpRoom;
  const setPreference = (key: string, value: boolean) => void updateSettings({ preferences: { ...settingsRef.current.preferences, [key]: value } }).catch((e) => flash(String(e)));
  viewCommands['toolbox.instantHelp'] = { label: tr('도구 설명 즉시 보기'), run: () => setPreference(INSTANT_TOOL_HELP, !toolHelp.instant), checked: toolHelp.instant };
  viewCommands['toolbox.helpOpen'] = { label: tr('아래에 도구 설명 펼치기'), run: floatingLayout ? undefined : () => setPreference(TOOL_HELP_OPEN, !helpOpen), checked: helpOpen,
    why: floatingLayout ? tr('도구를 줄로 띄워 두면 설명 구역이 없습니다. 격자로 바꾸면 보입니다.') : undefined };
  const panels: PanelHost = {
    ...host,
    commands: { ...host.commands, ...viewCommands },
    menu: (id) => viewMenus[id] ?? host.menu(id),
    render: (id) => {
      if (id === 'ai') return renderAiPanel();
      if (id === 'explorer') return (
        <ExplorerView
          project={project}
          recentProjects={recentProjects}
          current={doc ? { rel: doc.folio?.document.path ?? null, name: fileName(doc.path), pages: doc.pages.length, dirty: editState.dirty, readOnly } : null}
          openDocs={appWins.view && appWins.view.tabs.length > 1 ? appWins.view.tabs.map((t) => ({ id: t.id, title: t.title ?? '', dirty: t.dirty, active: t.active })) : null}
          onActivateDoc={(id) => void appWins.apply({ cmd: 'activate', doc: id })}
          actions={explorer}
        />
      );
      if (id === 'toolbox') return <ToolboxView tools={floatingLayout ? toolsPanel('edge', { layout: floatingLayout, onLayout: (v) => arrange(v) }) : toolsPanel('sidebar')}
        help={floatingLayout ? null : <ToolHelpSection id={tool} icon={toolDef(tool)?.icon} open={helpOpen} onToggle={() => setPreference(TOOL_HELP_OPEN, !helpOpen)} onRoom={setHelpRoom} />} />;
      return host.render(id);
    },
  };
  return { panels, hide, toolsPanel, explorer, toolHelp };
}
