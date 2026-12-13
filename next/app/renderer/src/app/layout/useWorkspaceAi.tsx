import { useEffect, useState } from 'react';
import { changeTargets, changedLabel } from '../../ai/changeTargets';
import { useDocumentId, useDocumentMarks } from '../../ai/useDocumentMarks';
import { markDocument, type Ask } from '../../ai/attachments';
import { SampleDraftScope } from '../../ai/SampleSuggestions';
import { ChatTabs } from '../../features/collab/chat/Tabs';
import { AiPanel } from '../../ai/Panel';
import { documentReferences } from '../../ai/references';
import { t as tr } from '../../i18n';
import { ReferenceDocument } from '../../features/collab/chat/references';
import { findItem, hitTest, layerLook } from '../../ui/overlay';
import type { AppLayoutContext } from '../../App';

type AiContext = Pick<AppLayoutContext,
  'doc' | 'vp' | 'tool' | 'commands' | 'openingSample' | 'project' | 'pageRev' | 'setTool' | 'info' | 'store' | 'setSelection'>;

export function useWorkspaceAi({
  doc, vp, tool, commands, openingSample, project, pageRev, setTool, info, store, setSelection,
}: AiContext) {
  const [asks, setAsks] = useState<(Ask & { path?: string })[]>([]);
  const aiDocumentId = useDocumentId(doc);
  const aiMarks = useDocumentMarks(doc, aiDocumentId, vp.scrollToTarget, tool === 'aiRegion');
  useEffect(() => setAsks([]), [doc?.path]);
  useEffect(() => {
    const receive = (event: Event) => {
      const ask = (event as CustomEvent<Ask>).detail;
      setAsks(previous => [...previous, {
        ...ask, path: doc?.path, specs: ask.specs.map(spec => ({ ...spec, document: aiDocumentId })),
      }]);
      commands['ai.showComposer']?.run?.();
    };
    window.addEventListener('folio-ai-ask', receive);
    return () => window.removeEventListener('folio-ai-ask', receive);
  }, [doc?.path, aiDocumentId, commands]);

  const renderAiPanel = () => (
    <SampleDraftScope opening={openingSample !== null}>
      <ReferenceDocument.Provider value={{doc,revision:pageRev,pick:active=>setTool(active?'aiRegion':'selection'),
        objectAt:(page,x,y)=>{const items=store.peek(page);return items?hitTest(items,page,[x,y],4/vp.scale,layerLook(info))?.top.id:undefined;}}}>
      <ChatTabs><AiPanel
        key={doc?.path ?? project?.info.root ?? null}
        documentId={aiDocumentId} path={doc?.path} revision={pageRev} pages={doc?.pages.length ?? 0}
        ask={asks[0]?.path === doc?.path ? asks[0] : undefined}
        consumed={ask => setAsks(previous => previous.filter(item => item !== ask))}
        pickRegion={() => setTool('aiRegion')}
        settings={() => commands['ai.settings']?.run?.()}
        references={() => documentReferences(info, store, project?.tree?.entries ?? [])}
        label={id => changedLabel(doc?.pages ?? [], id, page => findItem(store.peek(page), id)?.item)}
        reveal={async (_document, id) => {
          const targets = await changeTargets(doc?.pages ?? [], [id], page => store.load(page));
          if (!doc || !targets.length) throw Error(tr('이 문서에서 개체를 찾을 수 없습니다.'));
          const first = targets[0];
          if (first.itemId) setSelection([{ page: first.page, id: first.itemId, content: false }]);
          markDocument(doc.path, targets, true);
        }}
      /></ChatTabs></ReferenceDocument.Provider>
    </SampleDraftScope>
  );
  return { aiMarks, renderAiPanel };
}
