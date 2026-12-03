import { useEffect } from 'react';
import { SampleContext } from '../ui/SampleCards';
import { ai, runningLabel, useTurn, useTurnEvents } from '../ai/runtime';
import { PreviewEditContext, PreviewScopeContext } from '../ui/controls/usePreviewEdit';
import { t as tr } from '../i18n';
import { useWorkspaceAi } from './layout/useWorkspaceAi';
import { shortcutCommandList } from '../features/preferences/shortcuts';
import { ControlPanel } from '../ui/control';
import { FloatingControl, useControlBar } from '../ui/controlbar';
import { ActivityBar, DockArea, DockColumn, DockStrip, FloatingPanels } from '../ui/dock';
import { Icon } from '../ui/icons';
import { MenuBar } from '../ui/menu';
import { AppTabs } from '../ui/apptabs';
import { ToolHelpContext } from '../ui/toolhelpview';
import type { AppLayoutContext } from '../App';
import { DocumentArea } from './layout/DocumentArea';
import { WorkspaceOverlays } from './layout/WorkspaceOverlays';
import { useWorkspacePanels } from './layout/useWorkspacePanels';

export function AppLayout(context: AppLayoutContext) {
  const {
    previewSession, previewScope, showControl, allHidden, menus, commands, setWsMenu, workspaces,
    controlProps, colorPicker, toolLayout, showTools, flash, appWins, dock, project, openSample,
    openingSample, shortcutDialog, setShortcutDialog, workbench,
  } = context;
  const folioLayout = workbench.layout === 'folio';
  const { aiMarks, renderAiPanel } = useWorkspaceAi(context);
  const { dock: controlDock } = useControlBar();
  const aiTurn = useTurn();
  useTurnEvents(flash);
  const { panels, hide, toolsPanel, explorer, toolHelp } = useWorkspacePanels(context, {
    folioLayout, aiRunning: !!aiTurn, renderAiPanel,
  });
  const sidebar = folioLayout && !allHidden && <ActivityBar dock={dock} hide={hide} />;
  // Edit > Keyboard Shortcuts is the engine's app dialog (next/shared/dialogs/shortcuts.json); it is handed the commands and their default keys
  useEffect(() => {
    if (!shortcutDialog) return;
    setShortcutDialog(false);
    void window.folio.request({ cmd: 'openDialog', dialog: 'shortcuts', scope: 'app', values: { commands: shortcutCommandList(commands) } })
      .then(({ header }) => { if (!header.ok) flash(String(header.error)); });
  }, [shortcutDialog]);  // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <SampleContext.Provider value={{ openSample, openingSample }}>
    <PreviewEditContext.Provider value={previewSession}>
    <PreviewScopeContext.Provider value={previewScope}>
    <ToolHelpContext.Provider value={toolHelp}>
    <div className={`ws${showControl && !allHidden && controlDock === 'top' ? '' : ' no-control'}${showControl && !allHidden && controlDock === 'bottom' ? ' control-bottom' : ''}`}>
      <MenuBar
        menus={menus}
        commands={commands}
        right={
          <>
            {project && <span className="ws-project" title={project.info.root}><Icon name="project" size={14} />{project.info.name}</span>}
            <button className="ws-switch" onClick={(e) => setWsMenu(e.currentTarget.getBoundingClientRect())} title={tr('작업 영역')}>
              <Icon name="workspace" size={16} /> {workspaces.label} <Icon name="chevronDown" size={12} className="ws-chev" /></button>
          </>
        }
      />
      {showControl && !allHidden && controlDock === 'top' ? (
        <ControlPanel {...controlProps} />
      ) : <div />}
      {/* the control bar docked at the bottom or floating (build-c2: its menu's Dock at Bottom / Float) */}
      {showControl && !allHidden && controlDock === 'float' && <FloatingControl><ControlPanel {...controlProps} /></FloatingControl>}
      {colorPicker.element}
      <div className={`ws-main${!folioLayout && toolLayout === 'SINGLE_ROW' ? ' horizontal-tools' : ''}${folioLayout ? ' folio-layout' : ''}`} data-layout={workbench.layout}>
        {folioLayout ? sidebar : showTools && !allHidden && toolsPanel('edge')}
        <div className="ws-content">
          {/* Tab (Window ▸ Hide Panels) hides every panel: the sidebar with its tools, the docks and the floating panels; a second Tab shows
              them as they were (the dock layout is not touched). Shift+Tab hides the panels but the tools: the sidebar stays (dock.hidden) */}
          {!allHidden && <DockArea dock={dock} host={panels} hide={hide} area="left" sidebar={folioLayout} />}
          <div className="doc-col">{aiTurn && <button className="ai-turn-banner" onClick={()=>void ai('aiStop',aiTurn).catch(e=>flash(String(e)))}>{runningLabel()}</button>}
            <AppTabs aw={appWins} />
            <DocumentArea context={context} explorer={explorer} aiMarks={aiMarks} />
            {!allHidden && <DockArea dock={dock} host={panels} hide={hide} area="bottom" />}
          </div>
          {!allHidden && <DockStrip dock={dock} host={panels} hide={hide} />}
          {!allHidden && <DockColumn dock={dock} host={panels} hide={hide} />}
        </div>
      </div>
      {showControl && !allHidden && controlDock === 'bottom' && <ControlPanel {...controlProps} />}
      {!allHidden && <FloatingPanels dock={dock} host={panels} hide={hide} />}
      <WorkspaceOverlays context={context} />
    </div>
    </ToolHelpContext.Provider>
    </PreviewScopeContext.Provider>
    </PreviewEditContext.Provider>
    </SampleContext.Provider>
  );
}
