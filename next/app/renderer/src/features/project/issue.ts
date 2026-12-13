import { t as tr } from '../../i18n';

export function openIssueDialog(project: string, source: string, flash: (message: string) => void) {
  const folder = source.split('/').slice(0, -1).join('/');
  const fileName = tr('새 호') + '.folio';
  void window.folio.request({ cmd: 'openDialog', dialog: 'newIssue', scope: 'app',
    values: { project, source, folder, fileName } }).then(({ header }) => {
    if (!header.ok) flash(String(header.error));
  });
}
