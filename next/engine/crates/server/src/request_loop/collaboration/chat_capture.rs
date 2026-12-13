use super::*;
use folio_collab::store::blobs::Digest;

pub(super) fn render(context:&crate::requests::Context<'_>, current:&crate::Session, page_id:&str, spec:&Value)
    -> io::Result<([f64;4],Digest,Vec<u8>)> {
    let invalid=||io::Error::other("문서 참조를 확인할 수 없습니다.");
    let page=current.doc.spreads.iter().flat_map(|s|&s.pages).find(|p|p.id==page_id).ok_or_else(invalid)?.index;
    let mut selector=json!({"kind":spec["kind"],"page":page});
    for k in ["region","ids","story","start","end"] {
        if let Some(v)=spec.get(k) { selector[k]=v.clone(); }
    }
    let snapshot=crate::ai_context::build_with_images(context,current,&selector,false).map_err(|_|invalid())?;
    if selector["kind"]=="text" && (snapshot["text"]["end"]!=selector["end"] || snapshot["region"].is_null()) {return Err(invalid());}
    let ids:Vec<String>=serde_json::from_value(selector["ids"].clone()).unwrap_or_default();
    let mut args=json!({"page":page,"longEdge":192,"selection":!ids.is_empty()});
    if let Some(region)=snapshot.get("region"){args["region"]=region.clone();}
    let image=crate::attach_image::render_selected(&args,current,context.profiles,Some(&ids)).map_err(|_|invalid())?;
    Ok((serde_json::from_value(image["region"].clone())?,
        snapshot["structureHash"].as_str().ok_or_else(invalid)?.to_string().try_into().map_err(|_|invalid())?,
        folio_project::idmlparts::decode_base64(image["png"].as_str().ok_or_else(invalid)?).ok_or_else(invalid)?))
}
