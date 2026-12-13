import { tr } from '../../i18n';
import type { EditCommand } from '../../engine';

export async function chooseLocations(root: string, commands: EditCommand[]): Promise<EditCommand[] | null> {
  const result: EditCommand[] = [];
  for (const cmd of commands) {
    if ((cmd.op === 'placeGraphic' || cmd.op === 'relinkGraphic') && cmd.file && cmd.namedLocation === undefined) {
      const { header } = await window.folio.request({ cmd: 'projectNamedLocations', path: root, file: cmd.file });
      if (!header.ok) throw Error(String(header.error));
      const options = header.candidates as {name: string; reference: string}[];
      if (options.length) {
        const buttons = [tr('프로젝트 안으로 복사'), ...options.map(o => tr('@{0} 위치로 참조', {0:o.name})), tr('취소')];
        const index = await window.folioProject.chooseAssetLocation(tr('그림을 어디에서 사용할까요?'), cmd.file, buttons);
        if (index < 0 || index > options.length) return null;
        result.push(index ? { ...cmd, namedLocation: options[index - 1].name } : cmd);
        continue;
      }
    }
    result.push(cmd);
  }
  return result;
}
