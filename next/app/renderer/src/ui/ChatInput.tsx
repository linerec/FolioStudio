import { useRef, type ComponentPropsWithRef, type RefObject } from 'react';

type Props = Omit<ComponentPropsWithRef<'textarea'>,'onKeyDown'|'ref'> & {
  area?: RefObject<HTMLTextAreaElement|null>; submit():void; choose?(delta:number):void;
};
export function ChatInput({area,submit,choose,...props}:Props) {
  const composing=useRef(false);
  return <textarea {...props} ref={area} onCompositionStart={()=>{composing.current=true;}}
    onCompositionEnd={()=>{composing.current=false;}} onKeyDown={event=>{
      if(event.nativeEvent.isComposing || composing.current || event.keyCode===229)return;
      if(choose && (event.key==='ArrowDown' || event.key==='ArrowUp')){
        event.preventDefault();choose(event.key==='ArrowDown'?1:-1);
      }else if(event.key==='Enter' && !event.shiftKey){event.preventDefault();submit();}
    }}/>;
}
