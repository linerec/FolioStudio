import { useEffect, useState } from 'react';
import { tr } from '../../i18n';
import './namedLocations.css';

type LocationState = { folders: Record<string, string>; backgroundVerify: boolean };

export function NamedLocations({ root }: { root?: string }) {
  const [settings, setSettings] = useState<LocationState | null>(null);
  const [missing, setMissing] = useState<string[]>([]);
  const [name, setName] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  async function request(args: Record<string, unknown>, active = () => true) {
    setBusy(true);
    try {
      const { header } = await window.folio.request({ cmd: 'projectNamedLocations', path: root, ...args });
      if (!header.ok) {
        const reason = String(header.error);
        if (reason === 'location name differs only by case') throw Error(tr('대소문자만 다른 위치 이름이 이미 있습니다.'));
        if (reason === 'folder is unavailable') throw Error(tr('선택한 폴더를 열 수 없습니다.'));
        if (reason === 'invalid location name') throw Error(tr('이 위치 이름을 사용할 수 없습니다.'));
        throw Error(reason);
      }
      if (active()) {
        setSettings(header.settings as LocationState);
        setMissing(header.missing as string[]);
        setError('');
      }
    } catch (err) {
      if (active()) setError(err instanceof Error ? err.message : String(err));
    } finally { if (active()) setBusy(false); }
  }
  useEffect(() => {
    let active = true;
    if (root) void request({}, () => active);
    return () => { active = false; };
  }, [root]);
  if (!root) return <p>{tr('프로젝트를 열면 이 컴퓨터의 위치를 설정할 수 있습니다.')}</p>;
  async function choose(key: string) {
    const folder = await window.folio.chooseFolder(tr('위치에 폴더 지정…'), settings?.folders[key]);
    if (folder) await request({ name: key, folder });
  }
  return <div data-named-locations>
    {missing.length > 0 && <section><h4>{tr('이 컴퓨터에 설정할 위치')}</h4>{missing.map(key =>
      <p key={key}>@{key} <button type="button" disabled={busy} onClick={() => void choose(key)}>{tr('위치에 폴더 지정…')}</button></p>)}</section>}
    <p>{tr('폴더 변경 사항은 이 컴퓨터에 바로 저장됩니다.')}</p>
    {Object.entries(settings?.folders ?? {}).map(([key, folder]) => <div key={key} style={{ marginBottom: 10 }}>
      <strong>@{key}</strong><div style={{ overflowWrap: 'anywhere' }}>{folder}</div>
      <button type="button" disabled={busy} onClick={() => void choose(key)}>{tr('위치에 폴더 지정…')}</button>
      <button type="button" disabled={busy} onClick={() => void request({ name: key, remove: true })}>{tr('위치 연결 해제')}</button>
    </div>)}
    <label>{tr('위치 이름')} <input value={name} onChange={e => setName(e.target.value)} /></label>
    <button type="button" disabled={busy || !settings || !name.trim()} onClick={() => void choose(name.trim())}>{tr('위치에 폴더 지정…')}</button>
    <p><label><input type="checkbox" disabled={busy || !settings} checked={settings?.backgroundVerify ?? false}
      onChange={e => void request({ backgroundVerify: e.target.checked })} />{tr('프로젝트를 연 뒤 파일 내용 확인')}</label></p>
    {error && <p role="alert">{error}</p>}
  </div>;
}
