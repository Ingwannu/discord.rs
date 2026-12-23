# 크래시 failover (예고 없이 끝난 프로세스의 세션 이어받기)

작성: 2026-11-11. 기준: main `8f8f70b`(3.2.1 배포본). 브랜치 `feat/crash-failover`, 버전 3.3.0(미배포).
구현 위치: `src/gateway/handoff.rs`(체크포인트: `GatewayHandoff::checkpoint`, `SessionBeacon`,
`RunningShard`, `DeliveryLedger::resume_point_of`), `src/gateway/client.rs`(세션 공개),
`src/gateway/bot.rs`(시작 경로와 샤드 런타임 연결), `src/failover.rs`(`Failover`, `Leader`),
`src/failover/lock.rs`(리더 잠금), `src/failover/journal.rs`(세션 저널).
앞선 설계: `gateway-session-handoff.md`(3.2.0, 의도한 인계). 이 문서는 그 위에 얹는 부분만 다룬다.

## 1. 문제

운영 요청(2026-11-11): 봇을 여러 프로세스로 띄워 두고, 돌던 프로세스가 죽으면 대기하던 프로세스가 자동으로
역할을 이어받게 하고 싶다(IPC, 리더 선출, 자동 승격, 상태 유지, 리더가 둘이 되는 것 방지).

3.2.x가 이미 하는 것과 못 하는 것:

| 요구 | 3.2.x |
|---|---|
| 프로세스 간 메시지, 죽은 자식 재시작 | `sharding::process`(`ProcessShardManager`)가 한다. 샤드 묶음마다 자식 하나를 두는 구조다 |
| 의도한 교체에서 세션 이어받기 | `GatewayHandoff::request` → `take_sessions` → `resume_sessions` |
| **예고 없이 죽은 프로세스의 세션 이어받기** | 못 한다. 세션 스냅샷은 `request()` 뒤 정상적으로 멈춘 샤드만 기록한다 |
| **누가 봇을 돌릴지 정하기** | 없다 |

Discord 쪽 조건(Gateway › Resuming, Closing Connections): close 프레임 없이 끊긴 연결의 세션은 한동안 남고,
토큰·session id·sequence가 있으면 누구든 RESUME할 수 있다. 프로세스가 죽으면 커널이 소켓을 닫으므로 바로 이
경우다. 필요한 것은 (1) 죽기 전의 세션 정보를 프로세스 밖에 남기는 것, (2) 다음 프로세스가 정확히 하나만
나서게 하는 것이다.

## 2. 공개 API (3.3.0)

`gateway` 기능(추가만):

```rust
impl GatewayHandoff {
    /// 지금 프로세스가 멈추면 다음 프로세스가 재개할 수 있는 세션들. request()가 필요 없고 아무것도 닫지 않는다.
    pub fn checkpoint(&self) -> Vec<GatewaySession>;
}
```

`failover` 기능(새 기능, `gateway` + `fs4`):

```rust
pub struct Failover { /* 디렉터리, 주기 */ }
impl Failover {
    pub fn new(directory: impl Into<PathBuf>) -> Self;
    pub fn poll_interval(self, interval: Duration) -> Self;     // 기본 100 ms, 최소 10 ms
    pub fn journal_interval(self, interval: Duration) -> Self;  // 기본 1 s, 최소 10 ms
    pub async fn lead(&self) -> Result<Leader, DiscordError>;   // 리더가 될 때까지 기다린다
    pub async fn try_lead(&self) -> Result<Option<Leader>, DiscordError>;
}

pub struct Leader { /* 잠금 */ }
impl Leader {
    pub async fn journal(&self, name: &str) -> Result<SessionJournal, DiscordError>; // 클라이언트(계정)마다 하나
}

pub struct SessionJournal { /* 파일 */ }
impl SessionJournal {
    pub fn name(&self) -> &str;
    pub fn take_sessions(&mut self) -> Vec<GatewaySession>;      // 이전 리더가 남긴 것
    pub fn follow(&mut self, handoff: &GatewayHandoff);          // 주기적으로 checkpoint를 파일에 쓴다
    pub async fn hand_off(self, sessions: Vec<GatewaySession>) -> Result<(), DiscordError>; // 의도한 인계의 마지막 말
    pub async fn clear(self) -> Result<(), DiscordError>;        // 정상 종료: 이어받을 것 없음
}
```

디렉터리 구조:

```text
<directory>/                 0700 (없을 때만 만든다)
  leader.lock                0600, 리더의 PID 한 줄(사람이 보라고 쓴다. 읽지 않는다). 지우지 않는다
  <name>.sessions.json       0600, {"version":1,"written_at_ms":…,"sessions":[GatewaySession…]}
  <name>.sessions.json.tmp   쓰는 동안만
```

사용 흐름은 `src/failover.rs` 머리말의 예제와 `examples/failover_bot.rs`.

## 3. 체크포인트 (실행 중 스냅샷)

### 3.1 무엇을 읽는가

handoff 스냅샷과 같은 두 가지다. session id·resume URL은 게이트웨이 클라이언트(읽기 루프)가 갖고, 재개점은
전달 장부(`DeliveryLedger`)가 계산한다. handoff는 샤드가 멈춘 뒤에 둘을 읽으므로 서로 어긋날 수 없었다.
체크포인트는 샤드가 도는 중에 읽는다.

어긋나는 순간: 읽기 루프는 READY를 읽으면 곧바로 session id를 바꾸고, 그 뒤에 이벤트를 파이프라인에 넘긴다.
처리기가 그 READY를 볼 때까지 장부는 옛 세션의 sequence를 들고 있다. 그 사이에 둘을 읽으면 "새 session id +
옛 sequence"가 나오고, 그것으로 RESUME하면 Discord가 세션을 버린다.

```text
[Decision Log] 세션과 재개점의 짝 맞추기
- 목적과 의도: 실행 중 어느 순간에 읽어도 같은 세션의 session id와 sequence만 한 스냅샷이 되게 한다.
- 기존 구현 및 제약 조건: 두 값은 다른 태스크가 바꾼다. 읽기 루프는 기다리면 안 된다. 장부는 READY마다
  세션 번호(epoch)를 올리고, 읽기 쪽이 센 READY 수(`ready_read`)와 다르면 재개점을 내지 않는다.
- 검토한 주요 대안: (1) 그대로 읽어 합친다: 위의 잘못된 조합이 나온다. (2) session id도 장부가 READY
  이벤트에서 꺼내 한 잠금에 둔다: 조합은 정확하지만, 클라이언트가 세션을 버린 것(INVALID_SESSION, 4007,
  4009)과 resume URL을 버린 것을 장부가 모른다. (3) 클라이언트가 session id와 함께 "지금까지 읽은 READY
  수"를 공개하고(`SessionBeacon`), 그 수가 장부의 세션 번호와 같을 때만 스냅샷을 만든다.
- 선택한 방식: (3). `RunningShard::session`이 beacon을 읽고 `DeliveryLedger::resume_point_of(readies)`를 부른다.
- 다른 대안 대신 이 방식을 선택한 이유: 읽는 순서와 무관하게 짝이 맞고, 세션이 버려지면 바로 스냅샷에서
  빠진다. 읽기 루프에는 READY·세션 폐기·URL 폐기 때의 잠금 한 번만 더해진다(디스패치마다가 아니다).
- 장점, 단점 및 영향: 짝이 안 맞는 동안(READY를 읽고 핸들러에 넘길 때까지)은 스냅샷이 없다. 그때 죽으면
  다음 프로세스가 IDENTIFY한다. handoff에서 넘겨받은 세션은 READY가 없으므로 양쪽 모두 0에서 시작한다.
  READY 수는 읽을 수 없는 READY에도 올린다(장부가 모든 READY 디스패치를 세기 때문이다).
```

### 3.2 sequence 의미

handoff와 같은 값이다: 현재 세션에서 아직 핸들러에 넘기지 않은 가장 오래된 이벤트 − 1. 달라지는 것은
체크포인트를 읽은 뒤부터 프로세스가 죽을 때까지의 이벤트다.

| 이벤트 | 다음 프로세스에서 |
|---|---|
| 체크포인트 전에 핸들러에 넘겼고 끝남 | 다시 오지 않는다 |
| 체크포인트 전에 넘겼고 죽을 때 실행 중 | 다시 오지 않는다. 그 호출의 남은 일은 사라진다(최대 한 번) |
| 체크포인트 뒤에 넘김(끝났든 아니든) | 다시 온다(최소 한 번). 인터랙션의 두 번째 응답은 40060 |
| 읽었지만 넘기지 않음, 죽은 뒤 도착 | 다시 온다(손실 없음) |

체크포인트 주기가 짧을수록 반복되는 이벤트가 줄어든다. "끝난 이벤트까지만"으로 재개점을 잡으면 두 번째
행의 손실도 없앨 수 있지만, 레인별 완료 추적이 필요하고 handoff의 의미와 달라져서 하지 않았다(9절).

### 3.3 샤드의 생애와 체크포인트

- `ClientBuilder`의 세 시작 경로가 `match_sessions` 직후 `GatewayHandoff::begin`을 부른다. 이때부터
  `resume_sessions`로 받은 세션이 "받은 그대로" 체크포인트에 들어간다(`LiveEntry::Inherited`). 샤드가
  연결하기 전에 죽어도 그 세션이 다음 프로세스로 넘어가게 하기 위해서다.
- 샤드 런타임이 게이트웨이 클라이언트를 만들면 그 항목을 `LiveEntry::Running`으로 바꾼다. 바꾸기 전에
  클라이언트가 받은 세션을 beacon에 먼저 공개한다(`session_beacon`이 즉시 공개). 순서가 반대면 다른
  스레드의 체크포인트가 그 샤드를 빠뜨린다.
- 샤드가 어떤 이유로든 끝나면 항목이 사라진다(`ShardCheckpoint`의 `Drop`).
- `begin` 전에는 `checkpoint()`가 빈 목록이다. 저널은 "아직 모름"과 "세션 없음"을 구분해야 하므로 내부용
  `checkpoint_once_started`(`None` = 시작 전)를 쓴다. 구분하지 않으면 새 리더가 시작하자마자 이전 리더의
  세션을 빈 목록으로 덮어쓴다.

## 4. 리더 잠금

Decision Log는 `src/failover/lock.rs`의 `LeaderLock`에 있다. 요약:

- OS 파일 잠금(유닉스 `flock`, 윈도우 `LockFileEx`)을 `fs4`로 잡는다. 표준 라이브러리의 `File::try_lock`은
  Rust 1.89부터라 MSRV 1.88로는 쓸 수 없고, `libc::flock`은 `unsafe`다.
- 잠금은 열린 파일에 묶여 있어 프로세스가 끝나면 커널이 푼다. 리더가 죽었는지를 누가 판단할 필요가 없고,
  그래서 오판으로 리더가 둘이 되는 경로가 없다. PID 파일이나 만료 시간이 있는 임대는 그 판단이 필요하다.
- 기다리는 쪽은 `try_lock`을 `poll_interval`마다 부른다. 막히는 잠금 호출은 취소할 수 없어서, 대기하던
  프로세스가 종료할 때 tokio 런타임이 그 blocking 스레드를 끝없이 기다린다.
- `Leader`와 그 리더가 연 저널이 모두 사라질 때까지 잠금을 쥔다(`Arc<LeaderLock>`). 진행 중인 저널 쓰기도
  그 `Arc`를 쥐므로, 쓰기가 끝나기 전에는 다음 리더가 생기지 않는다.

리더가 둘이 되는 남은 경로와 대응:

| 경로 | 대응 |
|---|---|
| 잠금 파일을 지우고 새 프로세스가 새 파일을 만든다 | 라이브러리는 지우지 않는다. 문서에 지우지 말라고 적었다 |
| 잠금을 제대로 구현하지 않는 파일 시스템(NFS 등) | 로컬 파일 시스템만 지원한다고 적었다 |
| 프로세스마다 다른 디렉터리를 준다 | 설정 오류. 막을 방법이 없다 |

## 5. 세션 저널

Decision Log는 `src/failover/journal.rs`의 `JournalFile`에 있다. 요약:

- 임시 파일에 쓰고 rename한다. 리더가 쓰는 도중에 죽어도 파일은 온전한 기록 하나다. fsync는 하지 않는다:
  이 저널이 대비하는 것은 프로세스 종료이고 그때 페이지 캐시는 남는다. 깨진 파일은 "세션 없음"으로 읽는다.
- 모든 쓰기는 한 잠금(gate) 안에서 하고, 마지막 말(`hand_off`, `clear`)을 쓴 뒤에는 봉인한다. 주기 작업을
  abort해도 이미 시작한 blocking 쓰기는 멈출 수 없기 때문이다. gate가 그 쓰기를 마지막 말 앞에 세우고,
  뒤에 오는 쓰기는 봉인을 보고 그만둔다. 마지막 말의 쓰기가 실패하면 봉인하지 않는다(다시 시도할 수 있다).
- 같은 내용은 다시 쓰지 않는다. 조용한 봇은 디스크를 건드리지 않는다.
- 읽을 수 없는 저널(잘림, 다른 형식 버전, 권한)은 경고를 남기고 비어 있는 것으로 본다. 다음 쓰기가 덮어쓴다.
- 저널을 읽은 뒤에도 파일은 그대로 둔다(3.2.0의 "읽자마자 지운다"와 다르다). 새 리더가 자기 세션을 쓰기
  전에 죽으면 그다음 리더가 같은 스냅샷으로 다시 시도해야 하기 때문이다. 같은 스냅샷을 두 번 쓰면 이벤트가
  반복되거나 RESUME이 거절되는데, 둘 다 3.2절과 handoff의 fallback이 이미 다루는 경우다.
- 정상 종료 뒤 `clear`를 부르지 않으면 죽은 세션이 저널에 남는다. 다음 리더는 RESUME을 시도하고 거절당한
  뒤(약 2초) IDENTIFY한다. 손해는 그 2초와 경고 한 줄이다. `Drop`에서 지우지 않는 이유: panic으로 풀리는
  경로에서는 세션이 아직 살아 있으므로 저널이 남아야 한다.

```text
[Decision Log] 저널 파일을 라이브러리가 관리한다
- 목적과 의도: 크래시 대비 기록을 앱마다 다시 만들지 않게 한다.
- 기존 구현 및 제약 조건: 3.2.0은 스냅샷 파일을 앱 몫으로 두었다(`gateway-session-handoff.md` 6절 (D):
  위치·권한·교체가 배포 환경마다 다르다).
- 검토한 주요 대안: (1) 3.2.0처럼 `checkpoint()`만 주고 저장은 앱이 한다. (2) 저장소 trait를 두고 파일
  구현을 기본으로 준다. (3) 파일 구현만 주고, 다른 저장소가 필요한 앱은 `checkpoint()`를 직접 쓴다.
- 선택한 방식: (3). 위치는 앱이 정한다(`Failover::new`).
- 다른 대안 대신 이 방식을 선택한 이유: 주기 기록은 잠금과 순서가 맞아야 한다(잠금을 쥔 뒤에만 읽고,
  리더만 쓰고, 마지막 말 뒤에는 쓰지 않는다). 이것을 타입으로 묶어 두면 틀리게 쓸 수 없다: 저널은
  `Leader`에서만 열린다. (2)의 trait는 두 번째 구현(예: Redis)이 없어 모양을 검증할 수 없고, 만료 임대는
  "임대를 잃었다"는 신호가 더 필요해 파일 잠금과 인터페이스가 다르다. 필요해질 때 그 구현과 함께 정한다.
- 장점, 단점 및 영향: 여러 호스트에 걸친 failover는 앱이 `checkpoint()`와 자기 임대로 만들어야 한다.
  `fs4`(유닉스에서 `rustix`) 의존성은 `failover` 기능을 켠 때만 들어온다.
```

## 6. 한 프로세스에 클라이언트가 여럿일 때

봇 계정 여러 개를 한 프로세스에서 돌리는 봇(메인 + 서브봇)은 `Leader` 하나에 저널을 계정마다 연다
(`leader.journal("main")`, `leader.journal("sub-1")`). 잠금은 프로세스 단위이고 세션은 계정 단위이기 때문이다.
이름은 파일 이름이 되므로 ASCII 글자·숫자·`-`·`_` 1~64자만 받고, 한 리더가 같은 이름을 두 번 열 수 없다
(한 파일을 두 저널이 쓰면 gate가 둘이 된다).

## 7. 하지 않는 것과 이유

- **멈춘 리더 감지.** 살아 있지만 일하지 않는 프로세스는 잠금을 계속 쥔다. 감지하려면 "얼마나 조용하면
  죽은 것인가"를 정해야 하고, 그 판단이 틀리면 리더가 둘이 된다. 프로세스를 감독하는 쪽(systemd watchdog,
  컨테이너 health check)이 죽이면 그때 이어받는다.
- **프로세스 띄우기.** 대기 프로세스를 누가 유지할지는 배포 환경의 일이다(유닛 둘, 컨테이너 둘, 자식을
  다시 띄우는 부모). `sharding::process`의 부모에 얹는 방법은 샤드 묶음과 IDENTIFY 조율이 딸려 와서 맞지 않는다.
- **일부러 끈 것과 죽은 것의 구분.** 대기 프로세스는 잠금이 풀린 것만 본다. 봇을 끄려면 대기 프로세스부터
  끄거나 전부 한꺼번에 꺼야 한다. 리더가 "끄는 중"이라고 표시를 남기는 방법은 그 표시를 지우지 못하고 죽는
  경우(다음 시작이 아무도 리더가 되지 않음)를 만들어서 넣지 않았다.
- **여러 호스트.** 5절 Decision Log.
- **캐시·앱 상태 넘기기.** 이어받은 프로세스는 RESUMED를 받고 캐시가 비어 있다(handoff와 같다). 캐시를
  밖에 두려면 `CacheBackend`, 앱 상태는 앱의 저장소.
- **멀티 프로세스 샤딩과의 결합.** 자식마다 클라이언트가 따로라 자식마다 디렉터리가 필요하다. 지금은
  한 프로세스가 모든 샤드를 도는 클라이언트만 대상으로 한다.

## 8. 테스트

- `src/gateway/handoff.rs`: 세션과 재개점의 짝(새 READY를 읽었지만 처리 전, 처리했지만 공개 전, 세션 폐기),
  넘겨받은 세션의 체크포인트, 시작 전·시작 후·샤드 종료 뒤의 목록, `LiveSession`의 `Debug` 가림.
- `src/gateway/client.rs`: 세션이 바뀌는 모든 지점(`resume_from`, URL 폐기, 세션 폐기, READY, 읽을 수 없는
  READY)에서 beacon에 공개되는 값과 READY 수.
- `src/gateway/bot/tests.rs`(모의 게이트웨이, 빌더 경로):
  `a_process_that_stops_without_notice_is_resumed_from_its_last_checkpoint`는 프로세스 셋을 차례로 돌린다.
  1번은 핸들러가 멈춘 채 이벤트 하나가 뒤에 대기 중일 때 abort된다(close 프레임 없음). 2번이 체크포인트의
  sequence 3으로 RESUME해 대기하던 이벤트만 다시 받는다. 2번은 체크포인트 뒤에 이벤트 하나를 더 처리하고
  abort된다. 3번은 그 이벤트를 다시 받는다(최소 한 번). 마지막에 3번이 handoff해도 같은 세션이 기록된다.
  `a_session_discord_ended_leaves_the_checkpoint_until_the_next_ready_is_handled`는 RESUME이 거절된 샤드가
  새 READY를 핸들러에 넘길 때까지 체크포인트에 없는 것을 확인한다.
- `src/failover/tests.rs`: 잠금 독점과 승격, 대기 취소, 디렉터리·파일 권한(0700/0600), 저널 왕복(handoff,
  clear, 읽고도 남는 것), 계정별 저널과 이름 검사, follower(시작 전에는 쓰지 않음, 바뀔 때만 씀, 대상
  교체), 마지막 말 뒤의 늦은 쓰기와 그동안의 잠금 유지, 마지막 말 없이 놓은 저널(follower가 멈추고 잠금을
  놓는다), 읽을 수 없는 저널, 쓰기 실패와 회복, 쓸 수 없는 디렉터리, 주기 하한. `a_killed_leader_is_replaced_and_its_sessions_are_resumed`는 테스트 바이너리를 자식
  프로세스로 띄워 리더로 만들고 강제 종료한 뒤(유닉스 SIGKILL), 대기하던 쪽이 잠금을 얻고 자식이 남긴
  세션을 읽는 것을 확인한다.
- 변이 검사(cargo-mutants 27.1, 2026-11-11, `--all-features`, 라이브러리 테스트만): 이 기능의 파일(`failover*`,
  `gateway/handoff.rs`) 변이 175개 중 3분의 1 표본에서 49개를 돌렸다(나머지는 시간 제한으로 못 돌림). 컴파일되지 않는
  24개를 빼면 25개 중 테스트 실패 20개, 테스트가 멈춤 2개(`GatewayHandoff::request`·`requested`를 비운 것), 통과 3개였다.
  통과한 3개 중 하나는 실제 빈틈이었다: `Follower`의 `Drop`을 비워도 테스트가 통과했다(놓은 저널의 follower가 계속 돌며
  잠금을 쥔다). `a_dropped_journal_stops_following_and_gives_up_the_lead`를 더했고, 그 변이에서 실패하는 것을 확인했다.
  나머지 둘은 로그만 달라지는 변이다(`lead`의 "대기 중" 로그를 한 번만 찍는 조건, 없는 저널 파일을 경고 없이 넘기는 조건).
- 실제 Discord로는 확인하지 않았다(10절).

## 9. 남은 일과 알려진 한계

- 재개점을 "핸들러가 끝낸 이벤트"로 잡는 선택지(3.2절). 손실 없는 크래시 복구가 필요해지면 장부에 완료
  추적을 더한다.
- 대기 프로세스가 미리 연결을 열어 두는 방법은 없다. 이어받는 시간은 잠금 확인(최대 `poll_interval`) +
  연결 + RESUME이다(3.2.0 라이브 기록에서 handoff부터 RESUMED까지 약 0.47초).
- 저널의 `written_at_ms`로 오래된 세션을 건너뛰지 않는다. Discord가 끊긴 세션을 얼마나 유지하는지는 문서에
  없어서, 시도하고 거절당하면 IDENTIFY하는 기존 경로에 맡긴다.

## 10. 라이브 확인

윈도우에서는 빌드·테스트하지 않았다(CI는 ubuntu만 돈다). `fs4`와 표준 라이브러리 호출만 쓰므로 빌드될
것으로 보지만 확인한 것은 아니다.

실제 Discord로는 확인하지 않았다. 운영 봇 토큰으로 두 번째 세션을 여는 것은 금지다(`gateway-session-handoff.md` 7절). 운영과
분리된 테스트 봇으로 확인할 것: (1) 리더를 SIGKILL한 뒤 대기 프로세스가 RESUMED를 받는가, (2) 그 사이의
이벤트가 다시 오는가, (3) 끊긴 뒤 몇 초·몇 분까지 RESUME이 되는가.
