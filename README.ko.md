<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner-dark.svg">
    <img alt="Folio Studio — 오픈소스 출판 디자인 프로그램" src="docs/assets/banner-light.svg" width="100%">
  </picture>
</p>

<p align="center">
  <b>잡지·신문·책을 어디서든 열리는 프로젝트 폴더 하나로 만듭니다.</b><br>
  InDesign 문서를 잃지 않고 가져와 편집하고, 인쇄소에는 깨끗한 PDF/X 로 넘깁니다.
</p>

<p align="center">
  <a href="https://github.com/linerec/FolioStudio/actions/workflows/ci.yml"><img src="https://github.com/linerec/FolioStudio/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-2f6fdc?style=flat-square" alt="라이선스: Apache-2.0"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-30363d?style=flat-square" alt="플랫폼: Windows, macOS, Linux">
  <img src="https://img.shields.io/badge/engine-Rust-b7410e?style=flat-square&logo=rust&logoColor=white" alt="엔진: Rust">
  <img src="https://img.shields.io/badge/UI-Electron%20%2B%20React-47848f?style=flat-square&logo=electron&logoColor=white" alt="화면: Electron + React">
  <img src="https://img.shields.io/badge/MCP-ready-8a63d2?style=flat-square" alt="MCP 지원">
  <img src="https://img.shields.io/badge/status-alpha-e2557a?style=flat-square" alt="상태: 알파">
</p>

<p align="center">
  <a href="#-내려받기"><b>내려받기</b></a> ·
  <a href="#-기능"><b>기능</b></a> ·
  <a href="#-소스로-빌드"><b>빌드</b></a> ·
  <a href="#-구조"><b>구조</b></a> ·
  <a href="README.md"><b>English</b></a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/screenshots/light-hero.png">
    <img src="docs/assets/screenshots/hero.png" alt="잡지 펼침면과 프로젝트 탐색기, 패널 도크가 보이는 Folio Studio" width="100%">
  </picture>
</p>

## 💡 왜 Folio 인가

인쇄 디자인은 아직도 수십 년 전에 설계된 문서 형식 위에서 돌아갑니다. 링크한 그림은 절대 경로로 저장돼서, 폴더를 다른 드라이브나 NAS,
다른 운영체제로 옮기는 순간 링크가 끊깁니다. 어떤 그림은 문서 안에, 어떤 그림은 밖에 있고, 글꼴은 아예 들어가지 않습니다.
이것을 정리하는 방법은 '패키지'로 모든 것을 또 다른 폴더에 복사하는 것뿐입니다.

**Folio Studio 는 반대쪽에서 시작합니다. 프로젝트 폴더가 곧 문서입니다.** 레이아웃이 쓰는 모든 것이 폴더 하나 안에 있고, 프로젝트
기준 상대 경로와 내용 해시로 기억됩니다. 폴더를 통째로 다른 드라이브, NAS, 맥, 윈도우, 리눅스로 옮겨도 다시 이을 것 없이 그대로 열립니다.
그러면서도 업계의 언어를 씁니다. INDD·IDML 을 가져오고 IDML 로 내보내니, 지금까지의 작업을 그대로 가져올 수 있습니다.

## ✨ 기능

<table>
  <tr>
    <td width="33%" valign="top">
      <h3>📁 프로젝트 폴더</h3>
      모든 링크·그림·글꼴을 프로젝트 기준 상대 경로와 SHA-256 해시로 저장합니다. 폴더를 어디로 옮겨도 열립니다.
      잠금 파일과 원자적 저장으로 NAS 공유 폴더에서도 안전합니다.
    </td>
    <td width="33%" valign="top">
      <h3>🔁 InDesign 왕복</h3>
      INDD·IDML 을 가져오고 IDML 로 내보냅니다. 아직 이해하지 못하는 것은 원문 그대로 들고 있다가 다시 씁니다.
      가져오기·내보내기 보고서가 무엇이 달라지는지 정확히 알려 줍니다.
    </td>
    <td width="33%" valign="top">
      <h3>🖨️ 인쇄 출력</h3>
      투명도 병합을 포함한 PDF/X-4·X-1a·X-3, 사전 검사, 분판 미리보기, 내 컴퓨터에 설치된 ICC 프로파일로 하는 화면 교정,
      인쇄소용 패키지까지 한 번에.
    </td>
  </tr>
  <tr>
    <td width="33%" valign="top">
      <h3>✒️ 제대로 된 조판</h3>
      단락 조판기, 하이픈 넣기, 시각적 커닝과 시각적 여백 정렬, 한글 조판, 각주·미주, 표, 패스 위 글자, MathML 수식,
      색인, 책, 상호 참조, 데이터 병합.
    </td>
    <td width="33%" valign="top">
      <h3>🤖 MCP 로 AI 와 함께</h3>
      연결을 허용하면 AI가 열린 문서를 읽고 글·스타일·개체·페이지를 편집하며 출판 파일을 만듭니다. 저장과 내보내기는 별도로 허용합니다.
      0.2.0에서 연결된 서버의 도구 412개와 대표 작업 10개를 자동 시험으로 확인했습니다.
    </td>
    <td width="33%" valign="top">
      <h3>🦀 진짜 엔진</h3>
      문서 처리는 전부 Rust 엔진이 하고, 엔진은 라이브러리로도 쓸 수 있습니다. Electron + React 화면은 엔진이 그린 것을 보여 줍니다.
      오늘은 데스크톱에서, 나중에는 태블릿에서도.
    </td>
  </tr>
</table>

### 협업과 버전 기록

**파일 ▸ 협업 공간…**에서 다른 사람에게 페이지를 할당합니다. 참여자는 자기 작업 사본에서 편집하고, 연결이 끊겨도 계속 작업한 뒤 제출합니다. 호스트는 겹친 편집을 비교해 고르고, 수정을 요청하거나 승인하고 잠급니다. 팀 채팅에서는 지면의 개체나 글을 가리킬 수 있습니다. **창 ▸ 버전 기록**은 이전 버전을 프로젝트 안에 보관합니다. 미리 보고, 비교하고, 복원할 수 있습니다.

공식 중계 서버는 아직 없습니다. 같은 네트워크에서, 또는 호스트가 연 포트로 직접 연결하세요. 협업은 Windows PC 한 대에서 여러 앱 창으로 시험했고 인터넷 연결, 다른 운영체제, 여러 대의 컴퓨터에서는 아직 시험하지 못했습니다. [릴리스 노트](docs/releases/v0.3.0-alpha.md)

### AI 대화창

개체나 글을 고르고 **F9**를 누르면 왼쪽 AI 대화창에 붙습니다. 지면 일부를 묻고 싶으면 **Shift+Q**를 눌러 영역을 그리세요. 질문 한 번으로 바뀐 내용은 카드에서 확인하고 문서마다 한 번에 되돌릴 수 있습니다. 질문을 보내려면 먼저 직접 연결을 설정해야 합니다. Windows에서는 대본 제공자와 모의 ACP 에이전트로 시험했습니다. [릴리스 노트](docs/releases/v0.2.1-alpha.md)

![왼쪽 AI 대화창에 개체 하나와 지면 두 곳을 붙인 모습](docs/assets/ai-chat-selection.png)

*화면의 ‘scripted’는 대본으로 응답하는 시험용 연결입니다.*

## 📸 화면

<table>
  <tr>
    <td width="50%"><img src="docs/assets/screenshots/typography.png" alt="단락·문자 스타일 패널로 글 편집"><br><sub><b>조판</b> — 스타일·조판기·하이픈을 페이지 위에서 바로.</sub></td>
    <td width="50%"><img src="docs/assets/screenshots/color.png" alt="색 견본과 분판 미리보기"><br><sub><b>색</b> — 색 견본, 분판 미리보기, 화면 교정.</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/assets/screenshots/export.png" alt="PDF/X 내보내기 대화상자"><br><sub><b>출력</b> — PDF/X 내보내기, 사전 검사, 패키지.</sub></td>
    <td width="50%"><img src="docs/assets/screenshots/project.png" alt="문서·그림·글꼴이 정리된 프로젝트 탐색기"><br><sub><b>프로젝트</b> — 문서·그림·글꼴을 옮길 수 있는 폴더 하나에.</sub></td>
  </tr>
</table>

## ⬇️ 내려받기

**Windows**(x64)와 **macOS**(Apple Silicon)용 앱은 [Releases](../../releases) 에 있습니다. 압축을 풀고 `Folio Studio` 를 실행합니다.
리눅스는 [소스로 빌드](#-소스로-빌드)합니다.

> [!NOTE]
> 아직 코드 서명을 하지 않았습니다. 처음 실행할 때 Windows SmartScreen 과 macOS Gatekeeper 가 한 번 묻습니다.
> macOS 판은 Apple Silicon 맥 한 대에서 빌드하고 열어 보았습니다. 다른 맥에서 써 보시고 알려 주시면 큰 도움이 됩니다.

**견본 열어 보기:** [`samples/low-water`](samples/low-water) 폴더를 **파일 ▸ 프로젝트 열기**로 열면 화면 속 잡지를 직접 볼 수 있습니다.
Windows 에 들어 있는 바탕·맑은 고딕 글꼴을 쓰며, 다른 운영체제에서는 비슷한 글꼴로 바꿔 보여 줍니다.

**도움말 ▸ 기능 표본 열기 (Atlas)**에서 51쪽짜리 [기능 견본](samples/feature-atlas)을 열 수 있습니다. 29개 분류에 표본 181개가 있습니다.

**도움말 ▸ 잡지 샘플 열기**에서 가상의 강변 도시 가람솔의 장날을 담은 20쪽 한인 생활 월간지 [물굽이 서간](samples/riverbend-letters)을 열어 편집할 수 있습니다.

![물굽이 서간 창간호 표지와 시장 특집 펼침면](docs/assets/riverbend-preview.png)

## 🤖 AI 연결(MCP)

Windows와 Apple Silicon용 ZIP에는 `folio-mcp` 서버가 들어 있습니다. Windows에서는 압축을 풀고 Folio에서 프로젝트를 연 뒤 앱을 켜 둡니다.

1. **환경 설정 ▸ 일반**에서 **LLM 연결(MCP) 허용**을 켭니다. MCP 스위치 세 개는 모두 기본으로 꺼져 있습니다. 저장·내보내기가 필요하면 **LLM 이 파일을 쓸 수 있음**을 켭니다. 앱에서 잠금을 푼 데이터베이스의 자료를 다시 읽게 하려면 **LLM 이 데이터베이스 원본을 새로 고칠 수 있음**을 켭니다. 비밀번호는 Folio에서 직접 입력합니다. 비밀번호와 인쇄 작업은 MCP로 전달되지 않습니다.
2. **Claude Code**에서는 `<앱 폴더>`를 `Folio Studio.exe`가 있는 실제 폴더로 바꾸고 다음 명령을 실행합니다.

   ```sh
   claude mcp add --transport stdio folio -- "<앱 폴더>/resources/folio-mcp.exe" --attach
   ```

   **Claude Desktop**에서는 설정 파일의 `mcpServers`에 아래 항목을 추가합니다. 경로를 실제 위치로 바꾸고 Claude Desktop을 다시 시작합니다.

   ```json
   {
     "mcpServers": {
       "folio": {
         "command": "C:/Apps/Folio Studio/resources/folio-mcp.exe",
         "args": ["--attach"]
       }
     }
   }
   ```

3. AI에게 `appConnection`을 호출해 달라고 해서 `attached: true`인지 확인합니다. 이때 0.2.0 Windows 배포본에서 확인한 도구는 412개입니다. `coverage` 결과의 `attached`에는 쓸 수 있는 명령, 필요한 권한, 보류한 이유가 나옵니다. 연결이 꺼진 채 클라이언트를 시작했다면 Folio에서 연결을 켜고 MCP 서버를 다시 시작합니다.

Mac 실행 파일은 `Folio Studio.app/Contents/Resources/folio-mcp`에 있습니다. 리눅스에서는 소스로 빌드합니다. Windows에서 연결을 확인했고, 맥과 리눅스는 아직 실기에서 확인하지 못했습니다.

### AI 가 할 수 있는 일

아래 수는 0.2.0 Windows 배포본에서 센 것이며, 그 뒤 버전에는 명령이 더 있습니다. MCP 지원은 읽기 질의 99/99개와 핵심 편집 묶음 9/9개를 모두 쓸 수 있고, 대표 출판 작업 10개를 MCP 도구만으로 끝까지 마쳤다는 뜻입니다.

등록 명령 398개 중 343개를 쓸 수 있습니다. 프로젝트 밖 데이터 32개, 엔진 프로세스 제어 12개, 비밀번호·비밀 정보 6개, 프린터 4개, 끌기 전용 동작 한 개까지 총 55개는 의도적으로 막았습니다. 각 명령의 이유는 `coverage`에서 볼 수 있습니다.

| 작업 | Windows 배포본 |
|---|---|
| 원고와 그림 세 장으로 4쪽 잡지 만들기 | 통과 |
| IDML을 가져오고 넘친 글 고치기 | 통과 |
| 본문 단락 스타일을 문서 전체에 적용하기 | 통과 |
| 배치한 그림을 새 파일에 다시 연결하기 | 통과 |
| 사전 검사에서 찾은 오류 고치기 | 통과 |
| PDF/X-4로 내보내고 결과 확인하기 | 통과 |
| CSV로 명함 두 장 만들기 | 통과 |
| 기존 서식을 유지하면서 번역문 넣기 | 통과 |
| 목차·색인과 쪽 번호 확인하기 | 통과 |
| 인쇄소용 문서·링크·보고서 모으기 | 통과 |

[작업별 단계 수와 배포본 시험 결과](docs/releases/v0.2.0-alpha.md)

## 🛠 소스로 빌드

**Rust**(stable, edition 2024), **Node.js 22**, **Python 3.12**(패키지·검사 도구용)가 필요합니다.

```sh
git clone --recursive https://github.com/linerec/FolioStudio.git
cd FolioStudio/next/app
npm ci              # 화면 의존성
npm run build       # Rust 엔진(release) + 화면
npx electron .      # 실행
```

혼자 도는 앱으로 묶기:

```sh
python next/tools/package-app.py windows     # 또는 mac
```

고친 크레이트의 시험 돌리기:

```sh
cd next/engine
cargo test -p folio-model        # model, text, render, pdf, idml, project, ...
```

## 🧠 구조

```mermaid
flowchart LR
  UI["Electron + React 화면<br/>next/app"] -- "JSON 명령" --> Engine
  MCP["folio-mcp<br/>Claude · MCP 클라이언트"] -- "명령 · 질의" --> Engine
  subgraph Engine["folio-engine · Rust · next/engine"]
    direction TB
    Model[("문서 모델<br/>스프레드 · 스토리 · 스타일")]
    Text["글<br/>셰이핑 · 조판기"]
    Render["그리기<br/>tiny-skia"]
    Out["PDF/X · 사전 검사 · 패키지"]
  end
  Project[("프로젝트 폴더<br/>folio.project · .folio")] <--> Engine
  INDD["INDD 읽기<br/>native/indd-reader"] --> IDML["IDML 가져오기 / 내보내기"] --> Engine
```

- **문서는 엔진이 가진다.** 화면은 명령을 보내고 엔진이 그린 페이지를 보여 줍니다. 그래서 같은 명령을 스크립트나 LLM 도 보낼 수 있습니다.
- **`.folio` 는 IDML 의 상위 집합이다.** `.folio` 파일은 IDML 패키지에 모든 참조 파일의 목록(경로·해시·크기)을 더한 것입니다.
  Folio 전용 기능은 IDML 스크립트 레이블에 실려서 다른 IDML 도구를 거쳐도 남습니다.
- **말없이 잃는 것이 없다.** 모델의 모든 항목은 정확·근사·Folio 전용 가운데 하나로 등록되고, 등록되지 않은 항목이 있으면 시험이 실패합니다.

## 🗂 저장소 구성

```text
next/engine/crates/   model · text · render · pdf · idml · project · edit · server
                      preflight · package · color · links · spell · math · dbsource · textimport
next/app/             Electron 셸과 React 화면
next/oracle/          시험이 비교하는 기준 사례
native/compose/       줄바꿈과 간격
native/indd-reader/   INDD 읽기(원본은 읽기만 하고 쓰지 않음)
third_party/          INDD 가져오기가 쓰는 포크한 읽기 라이브러리
```

## 🧭 상태

Folio Studio 는 초기 **알파**(0.2)입니다. 가져오기, 편집, 조판, 색, PDF/X 출력까지 많은 것이 처음부터 끝까지 동작하지만,
1.0 전까지는 거친 곳과 형식 변경이 있을 수 있습니다. 아직 지원하지 않는 기능은 앱의 **도움말**에 모여 있습니다.

## 🤝 기여

이슈와 풀 리퀘스트를 환영합니다. 큰 변경은 먼저 이슈로 이야기해 주세요.
엔진 코드를 고치면 고친 크레이트(와 그것에 기대는 크레이트)의 시험을 돌려 주세요.

## 📄 라이선스

Folio Studio 는 [Apache License 2.0](LICENSE) 으로 배포합니다. 함께 넣은 사전·하이픈 패턴·글꼴·아이콘은 각자의 라이선스를
따릅니다. 자세한 것은 [NOTICE](NOTICE) 에 있습니다.

<sub>InDesign 은 Adobe Inc. 의 상표입니다. Folio Studio 는 독립 프로젝트이며 Adobe 와 관계가 없고 Adobe 의 보증을 받지 않았습니다.</sub>

<p align="center"><sub>고쳐 보고 싶었던 잡지 디자이너가 만들었습니다. ✍️</sub></p>
