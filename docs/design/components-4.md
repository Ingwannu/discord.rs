# 4.0.0 · Discord 컴포넌트와 권한 조회

기준은 2026-12-22 [discord-api-docs 5d4d536](https://github.com/discord/discord-api-docs/tree/5d4d536/developers)이다. 버전 4는 Git에서 사용할 수 있으며 crates.io에는 아직 배포하지 않았다.

## 구성과 데이터 흐름

1. 애플리케이션이 `src/builders/{components,container,media,modal}.rs`에서 화면을 구성한다. `try_build()`가 `src/request/{component,component/interactive,modal}.rs`의 타입별 제약과 메시지 전체의 개수, 중복 ID를 확인한다. 수동 생성한 요청도 같은 검증기를 쓴다.
2. 기존 REST와 인터랙션 응답이 Serde로 요청을 직렬화한다. 펼침 상태는 Discord 클라이언트에만 있다. 메뉴의 일반·위험 항목은 type 26으로, 링크는 URL로 연결된다. 색상 선택기는 모달 안의 Label에서만 사용한다.
3. 게이트웨이와 HTTP 인터랙션이 같은 수신 타입을 사용한다. `src/model/component.rs`는 갤러리, 접이식 항목, 메뉴 그룹을 구별한다. `iter()`는 숨겨진 자식과 메뉴 항목도 깊이 우선으로 돌며 그룹 래퍼를 세지 않는다. `src/parsers/modal.rs`의 `get_color_value`로 선택하지 않은 필드와 없는 필드를 구분한다.
4. `src/http/permissions.rs`는 네 GET 경로를 기존 라우트 표와 단일 전송 루프에 연결한다. 서버 계산 결과는 `PermissionsResponse.permissions`에서 읽는다. 채널 조회의 `implicit`은 생략, true, false를 보존한다. 네트워크 호출 없이 계산하려면 기존 permissions 모듈도 사용할 수 있다.

## [Decision Log]

- 목적과 의도: 앱이 직접 JSON을 조합하지 않고도 새 컨트롤의 작성, 전송, 수신, 검증을 지원한다.
- 기존 구현 및 제약 조건: 갤러리와 접이식 영역은 같은 items 키를 공유한다. 체크박스의 default는 불리언이고 색상은 24비트 정수다. 행에 버튼과 메뉴를 섞을 수 있지만 선택 메뉴는 단독으로 둔다.
- 검토한 주요 대안: RawComponent로만 처리하거나 수신 트리를 Value로 보관하는 방식과, 공개 모델을 확장하는 방식을 비교했다.
- 선택한 방식: 기존 Rust와 Serde 구조를 유지하고 항목과 기본값을 타입으로 나눴다. 위치별 요청 타입과 메시지 전체 검증을 함께 사용한다.
- 다른 대안 대신 이 방식을 선택한 이유: 중첩된 항목의 ID와 개수를 전송 전에 확인할 수 있고, 수신 시 갤러리의 기본값이 접이식 항목을 삼키지 않는다. 최초 선택 상태와 사용자가 고른 검정색도 구분한다.
- 장점, 단점 및 영향: API별 타입 추론과 재귀 검증을 유지한다. 공개 구조체 필드, 열거형 매칭과 갤러리 접근 코드는 이전이 필요해 메이저 버전을 올렸다. RawComponent로 넣은 임의 데이터의 내부까지 검증하지 않는다.

## 검증과 배포

- `cargo run --locked --example component_notice`로 외부 접속 없이 공지와 모달의 페이로드를 확인한다. 공식 샘플은 `python3 ci/doc_examples.py --docs <checkout>`로 갱신하고 변경을 검토한다.
- `python3 ci/api_drift.py --docs <checkout> --fail-on-drift`는 문서 기준 REST 경로 238/238과 Gateway 디스패치 이름 79/79를 비교한다. 무시한 문서 경로와 이벤트는 0개다. 각 필드나 테스트의 라인 커버리지는 이 수치에 포함되지 않는다.
- 전체 기능·기본 기능 테스트, Clippy, MSRV, rustdoc 및 라인 커버리지 절차는 `discordrsdocs/docs/guide/testing-and-coverage.md`를 따른다. 실제 앱은 검증한 Git 커밋을 고정하고 Cargo.lock을 함께 보관한다.
