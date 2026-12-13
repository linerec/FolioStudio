import type { AppContext } from '../../app/context';
import { findItem, type ItemInfo } from '../../inspect';
import { tr } from '../../i18n';
import { VersionHistory } from './Panel';

function storyFrame(items:ItemInfo[],id:string):ItemInfo|undefined{
  for(const item of items){if(item.text?.story===id)return item;const nested=storyFrame(item.children,id);if(nested)return nested;}
}
export function WorkspaceHistory({context:c}:{context:AppContext}){
  const doc=c.realDoc;
  if(!doc?.folio)return <p className="p-empty">{tr('프로젝트 문서를 열어 주세요.')}</p>;
  const pages=doc.pages.flatMap(p=>p.id?[{...p,id:p.id}]:[]);
  const stories=c.selection.flatMap(s=>findItem(c.store.peek(s.page),s.id)?.item.text?.story||[]);
  async function locate(id:string,page:string,kind:string,allowed?:string[]){
    const accessible=pages.filter(p=>!allowed||allowed.includes(p.id));
    const ordered=page?[...accessible.filter(p=>p.id===page),...accessible.filter(p=>p.id!==page)]:accessible;
    for(const target of ordered){
      if(kind==='Page'&&target.id===id){c.setMasterView(null);c.vp.scrollToPage(target.index);c.setSelection([]);return;}
      const items=await c.store.load(target.index);
      const item=findItem(items,id)?.item||(kind==='Story'&&items?storyFrame(items.items,id):undefined);
      if(item){c.setMasterView(null);c.setSelection([{id:item.id,page:target.index,content:false}]);c.go({page:target.index,bounds:item.bounds});return;}
    }
    c.flash(tr('현재 페이지에서 해당 개체를 찾을 수 없습니다.'));
  }
  return <VersionHistory key={doc.path} document={doc.folio.document.id} dirty={c.editState.dirty} pages={pages} stories={stories} selection={c.selection.map(s=>s.id)}
    scope={c.historyScope} resetScope={()=>c.setHistoryScope(undefined)} writable={!c.readOnly&&c.editable} applied={c.afterEdit} go={(...args)=>void locate(...args)}
    showChat={()=>{c.setAllHidden(false);c.dock.showView('ai');}}/>;
}
