# discord.rs 한국어 문서

이 문서는 discord.rs 3.0.0 기준으로 갱신되었습니다. 현재 공개 API는 타입드 Gateway 런타임, 타입드 REST 클라이언트, HTTP Interactions Endpoint, Components V2 빌더, 캐시/컬렉터 계층, 샤딩 헬퍼, 고수준 앱 프레임워크, Webhook Events, Lobby 헬퍼, Voice 런타임 기반을 포함합니다.

브랜드 표기는 `discord.rs`를 사용하고, crates.io 패키지 이름과 Rust import 경로는 `discordrs`를 유지합니다.

## 빠른 링크

- [시작하기](#/ko/guide/getting-started)
- [2.x에서 3.0으로 옮기기](#/ko/guide/migration-3.0): 2.0.2·2.2.0 봇을 위한 영역별 깨지는 변경과 전후 코드
- [아키텍처](#/ko/guide/architecture)
- [사용 가이드](#/ko/guide/usage-guide)
- [빌더 API](#/ko/api/builders)
- [Gateway API](#/ko/api/gateway)
- [HTTP 및 헬퍼 API](#/ko/api/http-and-helpers)

## 주요 표면

- `Client`: `EventHandler::handle_event(...)` 기반의 타입드 Gateway 봇 런타임
- `RestClient`: route별 rate-limit 상태를 관리하는 타입드 REST 클라이언트
- `try_typed_interactions_endpoint(...)`: Ed25519 검증을 포함한 signed HTTP Interactions Endpoint
- `AppFramework`: slash command, component, modal submit을 라우팅하는 고수준 앱 프레임워크
- 명령 빌더, Components V2 빌더, 캐시 매니저, 컬렉터, 샤딩 supervisor
- `discordrs::sharding::process`의 `ProcessShardManager`: discord.js `ShardingManager`에 해당하는 멀티 프로세스 샤딩
- `connect_voice_runtime(...)`, `VoiceOpusDecoder`, `voice-encode`, `AudioPlayer` 재생 파이프라인, 런타임이 직접 운영하는 DAVE 종단 간 암호화
- 2026-05-02 기준 공식 Discord REST route shape 223개 전체 매핑 audit, 그리고 Webhook Events, Lobby, Poll, Subscription, Entitlement, Soundboard, Thread, Forum, Invite, Integration 등 Discord API 표면의 타입드 모델과 래퍼
- 2.1 추가 사항: `RestClient::with_reason(...)` 감사 로그 사유, 길드 생성/삭제/템플릿/MFA 라우트, `with_response=true` 인터랙션 콜백, 메시지 전달(`forward_message`) 헬퍼, Poll 인텐트, IDENTIFY 초기 presence, `Context::fetch_members(...)` 멤버 청크 수집, 동시(Concurrent) 이벤트 디스패치 모드, GUILD_CREATE 캐시 반영, 재시도 강화된 REST 전송 계층
- 2.2.0 추가 사항: discord.js 스타일 사용성 계층 — `discordrs::response::InteractionResponder`의 `interaction.reply(...)` 계열 응답 메서드(중복 응답은 로컬에서 원자적으로 실패), `discordrs::model_ext` 엔티티 편의 메서드(`message.reply`, `member.timeout`, `guild.create_channel`, `channel.send`, `user.dm` 등), `ProcessShardManager` 멀티 프로세스 샤딩과 `broadcast(...)`, `AudioPlayer`/`AudioResource` 오디오 재생 파이프라인, 컬렉터 stop 핸들/idle 타임아웃/종료 사유, 빌더 `validate()`/`try_build()` 검증, `RestClient::builder()` 구성, 기본 allowed mentions, 외부 `CacheBackend` 연동과 `sweep_interval` 설정, 타입드 `Message.components`/`ResolvedData`/`MessageInteractionMetadata`

## 설치 예시

```toml
[dependencies]
# 기본 REST, 모델, 빌더
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0" }

# 타입드 Gateway 봇 런타임
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["gateway"] }

# Interactions Endpoint와 앱 프레임워크
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["interactions"] }

# Gateway 캐시와 컬렉터
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["gateway", "cache"] }
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["gateway", "collectors"] }

# Voice receive / Opus decode, DAVE 종단 간 암호화 포함
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["voice"] }

# PCM to Opus encode
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["voice", "voice-encode"] }
```

## DAVE 상태

`voice` 기능은 Discord voice handshake, UDP/RTP transport, Opus frame 송수신, transport 암호화 처리, Opus PCM decode, 그리고 DAVE 종단 간 암호화를 제공합니다. Discord는 Stage가 아닌 모든 음성 채널에 DAVE를 요구하므로(닫힘 코드 4017), 음성 런타임이 MLS 그룹에 직접 참여해 `AudioPlayer`와 일반 송신 메서드의 프레임을 암호화하고 받은 프레임을 화자별로 복호화합니다. `connect_voice_runtime_with_options(config, VoiceConnectOptions::new(channel_id))`로 연결하면 그렇게 동작하고(`Context::connect_voice_runtime_with_dave`도 이 방식), 옵션 없는 `connect_voice_runtime`은 3.0.0처럼 DAVE를 호출자에게 맡깁니다. `dave` 기능은 `voice`의 별칭입니다. 받은 페이로드가 정확히 Opus 무음 프레임(`F8 FF FE`)이면 그대로 돌려줍니다. 런타임이 운영하는 DAVE 경로는 아직 실제 Discord에서 검증하지 않았습니다(2.0.0의 라이브 검증은 MLS를 손수 진행한 전환만 다룸). 자세한 내용은 [음성과 DAVE](api/voice.md)에 있습니다.

## 언어 전환

문서 셸의 `LANG` 버튼으로 영어와 한국어 문서 섹션을 전환할 수 있습니다.
