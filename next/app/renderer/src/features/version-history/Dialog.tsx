import { useLayoutEffect, useRef, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { tr } from '../../i18n';

export function Dialog({title,close,children}:{title:string;close:()=>void;children:ReactNode}){
  const ref=useRef<HTMLDialogElement>(null);
  useLayoutEffect(()=>{const dialog=ref.current!;dialog.showModal();return ()=>dialog.close();},[]);
  return createPortal(<dialog className="vh-dialog" role="dialog" ref={ref} aria-label={title}
    onCancel={e=>{e.preventDefault();close();}} onKeyDown={e=>e.stopPropagation()}>
    <header><h2>{title}</h2><button onClick={close}>{tr('닫기')}</button></header>{children}
  </dialog>,document.body);
}
