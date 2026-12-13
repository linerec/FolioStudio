type Page={index:number;width:number;height:number};
export async function pageImage(page:Page,previewSession?:string) {
  const scale=Math.min(1,560/Math.max(page.width,page.height));
  const {header,body}=await window.folio.request({cmd:'render',page:page.index,scale,previewSession});
  if(!header.ok)throw Error(header.error);
  const canvas=document.createElement('canvas');canvas.width=header.width;canvas.height=header.height;
  canvas.getContext('2d')!.putImageData(new ImageData(new Uint8ClampedArray(body),canvas.width,canvas.height),0,0);
  return canvas.toDataURL();
}
