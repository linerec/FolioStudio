import type { ComponentProps } from 'react';

export function ChatChip({png,children,...props}:ComponentProps<'button'> & {png?:string}){
  return <button type="button" {...props}>{png?.startsWith('data:image/png;base64,') && <img src={png} alt=""/>}{children}</button>;
}
