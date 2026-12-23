# 2026년 10~12월 메시지 수신 모델과 CDN 형식

2026-12-23에 [Discord 변경 기록](https://github.com/discord/discord-api-docs/blob/5d4d536/developers/change-log.mdx)과 같은 리비전의 [메시지](https://github.com/discord/discord-api-docs/blob/5d4d536/developers/resources/message.mdx), [컴포넌트](https://github.com/discord/discord-api-docs/blob/5d4d536/developers/components/reference.mdx), [이미지 형식](https://github.com/discord/discord-api-docs/blob/5d4d536/developers/reference.mdx) 명세를 기준으로 정리했다. REST 경로와 게이트웨이 이벤트 이름만 비교하는 검사에서는 기존 응답에 추가된 필드를 잡을 수 없어 다음 항목에 별도 회귀 테스트를 둔다.

| 발표일 | 적용 범위 | 구현과 확인 방법 |
| --- | --- | --- |
| 10월 28일 | 첨부·임베드·컴포넌트 미디어 검사 결과 | `src/bitfield.rs`의 도메인별 플래그와 `Attachment::attachment_flags()`, `Embed::embed_flags()`, `EmbedMedia.flags`, `UnfurledMediaItem.content_scan_metadata`를 사용한다. `delayed_message_scan`이 수정 이벤트에만 도착하는 결과와 미지의 비트를 확인한다. |
| 11월 16일 | 비공개 채널 정보 제한 | `Channel::is_obfuscated()`가 기존 플래그를 검사한다. `channel_obfuscation_is_detected_from_the_flag_not_the_name`은 이름이 같은 일반 채널도 포함한다. 기존 게이트웨이 선택 플래그가 없어도 제한은 적용된다. HTTP 서버 채널 목록에 없는 채널을 삭제로 단정하지 않는다. |
| 11월 23일 | 오디오 링크 미리보기 | `src/model/embed.rs`의 `Embed::is_audio_embed()`와 `Embed.audio.as_deref()`로 인라인 오디오를 읽는다. `audio_preview`에서 전체 필드, 빈 오디오 객체, URL 없는 비디오를 검증한다. |
| 11월 30일 | 봇 입장 메시지의 실행 주체 | `Message.actor`로 추가한 사람을 읽는다. `Message.author`는 입장한 봇이다. `bot_join_actor`에서 일반 응답과 게이트웨이, 필드 생략·수정·교체·삭제를 확인한다. |
| 12월 4일 | 정적·애니메이션 AVIF | `src/model_ext.rs`의 `CdnImageFormat`을 사용자 아바타와 배너, 길드 아이콘과 배너, 길드 멤버 아바타와 배너, 커스텀 이모지의 `*_url_with_format`에 전달한다. `explicit_cdn_formats`가 형식·크기 조합과 이미지 부재를 확인한다. |
| 12월 10일 | 연령 제한 라벨 | Discord Developer Portal의 앱 설정이다. 개발자는 포털에서 라벨 및 상태를 확인한다. 이 변경에는 호출할 공개 봇 REST 경로나 새로운 수신 필드가 명시되지 않았다. |

Social SDK, 개발자 포털 운영, 서드파티 링크의 렌더링 결과는 봇 클라이언트가 직접 구현하는 범위를 벗어난다. 실제 채널이나 계정에 이벤트를 보내지 않고 직렬화, 이벤트 디코딩, 패치 적용, URL 형식을 로컬에서 확인한다.

## 사용과 마이그레이션

- `user.avatar_url_with_format(CdnImageFormat::AnimatedAvif, Some(128))`은 커스텀 아바타가 있을 때 `.avif?size=128&animated=true`로 끝나는 주소를 돌려준다. 크기는 16~4096 사이의 2의 거듭제곱으로 지정한다. 기존 `avatar_url`, `icon_url`, `banner_url`의 자동 PNG·GIF 선택은 유지한다. `display_avatar_url_with_format`의 기본 아바타는 Discord의 PNG 규칙을 따른다.
- 기존 코드가 수신 모델을 구조체 리터럴로 직접 만들면 `Message`에 `actor: None`을 채운다. `MessageUpdate::new`는 실행 주체를 기본적으로 생략한다. `Embed`와 `EmbedMedia`는 추가 필드에 `..Default::default()`를 사용할 수 있다. `EmbedAudio`의 네 필드는 모두 선택 사항이다.
- 미디어 검사 결과는 나중에 `MESSAGE_UPDATE`로도 들어온다. 결과 부재와 값 0을 구별할 때는 각각의 원본 `Option`을 확인한다. `attachment_flags()`와 `embed_flags()`는 비트 연산 편의를 위해 생략을 0으로 매핑한다.

## [Decision Log]

- 목적과 의도: 같은 메시지에서 시스템 동작의 주체와 작성자를 구별하고 서버가 나중에 보낼 수 있는 미디어 결과를 안전하게 읽는다.
- 기존 구현 및 제약 조건: 메시지 수신은 REST와 게이트웨이가 같은 모델을 공유하며 부분 수정은 `MessageUpdate`가 캐시된 객체에 병합한다. 플래그의 비트 위치는 미디어 종류마다 다르다. 이미지 형식은 기존 편의 메서드가 자동 선택한다.
- 검토한 주요 대안: 작성자를 실행 주체로 대체하는 방식, 모든 비트를 하나의 정수 상수 목록으로 제공하는 방식, 기존 URL 메서드의 출력 형식을 전역 변경하는 방식을 검토했다.
- 선택한 방식: Rust의 `Option<Arc<User>>`와 `NullablePatch<Box<PartialUser>>`로 실행 주체를 분리한다. 부재·명시적 null·일부 필드 갱신을 기존 Serde 패치 규칙으로 구분한다. 비트 이름과 값은 플래그 타입마다 한 번만 정의한다. URL은 명시적 출력 형식을 추가로 받는 메서드를 둔다.
- 다른 대안 대신 이 방식을 선택한 이유: 봇이 초대한 사람으로 잘못 표시되는 일을 막고, 임베드의 5번 비트와 첨부의 5번 비트처럼 뜻이 다른 플래그가 섞이지 않게 한다. 기존 호출자의 출력 형식은 바뀌지 않는다.
- 장점, 단점 및 영향: 메시지 단위로 실행 주체를 보관하므로 작성자용 사용자 캐시를 덮어쓰지 않는다. 메시지마다 선택 포인터 하나가 늘고, 실제 오디오·실행 주체 패치가 있을 때만 해당 객체를 추가 할당한다. 출력용 임베드와 수신용 미디어 필드는 계속 분리한다.

테스트는 리포지토리 루트에서 `cargo +1.99.0 test --locked --all-features --lib -- bot_join_actor delayed_message_scan audio_preview explicit_cdn_formats obfuscat`으로 실행한다. 이 변경에는 추가 환경 변수나 저장소 마이그레이션이 없다.
