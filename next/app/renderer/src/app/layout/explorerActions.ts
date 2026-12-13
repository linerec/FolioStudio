import { t as tr } from '../../i18n';
import { openIssueDialog } from '../../features/project/issue';
import { openNewProject, documentPath } from '../../project';
import type { ExplorerActions } from '../../ui/sidebar';
import type { AppLayoutContext } from '../../App';

/** The engine's New Folder refusals (folio_project::newfile codes), in the user's words. */
const folderError = (e: string) => {
  const [code, rest] = [e.split(':')[0], e.slice(e.indexOf(':') + 1).trim()];
  if (code === 'name_required') return tr('폴더 이름을 넣으세요.');
  if (code === 'bad_name') return tr('폴더 이름으로 쓸 수 없습니다: {0}', { 0: rest });
  if (code === 'name_collision') return tr('같은 이름(대소문자나 글자 모양만 다른 것 포함)이 이미 있습니다: {0}', { 0: rest });
  if (code === 'folder_missing') return tr('폴더가 없습니다: {0}', { 0: rest });
  if (code === 'outside_project') return tr('프로젝트 폴더 밖에는 만들 수 없습니다.');
  return e;
};

type ExplorerContext = Pick<AppLayoutContext,
  'commands' | 'flash' | 'doc' | 'placement' | 'setImportSource' | 'open' | 'loadProject'
  | 'libraryMenu' | 'bookMenu' | 'newDocument' | 'editable'>;

export function createExplorerActions({
  commands, flash, doc, placement, setImportSource, open, loadProject, libraryMenu, bookMenu, newDocument, editable,
}: ExplorerContext, projectRoot: string | null): ExplorerActions {
  return {
    open: (rel) => { if (projectRoot) void open(documentPath(projectRoot, rel)); },
    openBook: (rel) => bookMenu.openFile(rel),
    openLibrary: (rel) => libraryMenu.openFile(rel),
    place: editable && doc ? (file) => void placement.begin([file]) : null,
    placeWhy: doc ? tr('이 문서는 편집할 수 없어 그림을 놓을 수 없습니다.') : tr('그림을 놓으려면 문서를 먼저 여세요.'),
    importDoc: async (file) => { const f = file ?? (await window.folio.openDialog()); if (f) setImportSource(f); },
    reveal: (file) => void window.folio.reveal(file),
    refresh: () => { if (projectRoot) void loadProject(projectRoot); },
    openAssets: () => commands['panel.projectAssets'].run?.(),
    newDocument: () => newDocument(),
    newIssue: source => { if (projectRoot) openIssueDialog(projectRoot, source, flash); },
    newBook: (folder) => { if (projectRoot) void window.folio.request({ cmd: 'openDialog', dialog: 'newBook', values: { project: projectRoot, folder, book: '', fileName: tr('책 1') + '.foliobook' } }); },
    newLibrary: (folder) => { if (projectRoot) void window.folio.request({ cmd: 'openDialog', dialog: 'newLibrary', values: { project: projectRoot, folder, library: '', sort: 'newest', fileName: tr('라이브러리') + '.foliolibrary' } }); },
    newFolder: async (folder, name) => {
      if (!projectRoot) throw new Error(tr('열린 프로젝트가 없습니다.'));
      const { header } = await window.folio.request({ cmd: 'projectNewFolder', root: projectRoot, folder, name });
      if (!header.ok) throw new Error(folderError(String(header.error)));
      await loadProject(projectRoot);
      return String(header.path);
    },
    newProject: openNewProject,
    openProject: () => commands['file.openProject']?.run?.(),
    openRecent: (root) => void open(root),
    note: flash,
    path: (rel) => (projectRoot ? documentPath(projectRoot, rel) : rel),
  };
}
