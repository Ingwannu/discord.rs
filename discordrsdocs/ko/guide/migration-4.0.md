# discordrs 4.0 이전 안내

4.0.0은 Git에서 제공한다. 운영 봇은 검토한 커밋의 `rev`를 지정하고 Cargo.lock을 보관한다. 오프라인 빌드는 같은 커밋에서 cargo vendor를 실행하고 출력된 소스 대체 설정을 사용한다.

```toml
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["gateway"] }
```

## 기존 코드 변경

- `gallery.items[0].media` 대신 `gallery.gallery_items().next().map(|i| &i.media)`를 쓴다. items에 갤러리와 접이식 항목이 모두 올 수 있다. `collapsible_items()`로 제목·설명·펼침 여부와 자식을 읽는다. `iter()`는 접힌 영역과 메뉴 내부까지 방문한다.
- 체크박스 초기값은 `default_checked()`로, 색상은 `default_color()`와 `value_color()`로 읽는다. 모달 제출을 열거형으로 처리하는 경우 `V2ModalComponent::ColorPicker`를 추가한다. `get_color_value("accent")`의 None은 항목 없음, Some(None)은 선택 해제, Some(Some(0))은 검정이다.
- 메시지·메시지 수정·임베드·미디어 구조체를 직접 만들 때 새 선택 필드를 채운다. 부분 객체에는 `MessageComponent::new(kind)`와 `MessageUpdate::new`를 권장한다. `Message.actor`는 봇을 추가한 사람을, `Embed.audio.as_deref()`는 오디오 메타데이터를 제공한다.
- `ActionRow::Mixed`는 버튼과 메뉴의 순서를 유지한다. 메뉴의 위험 스타일은 2이고 일반 버튼의 위험 스타일은 4이므로 컴포넌트 종류에 맞는 타입을 쓴다.

## 컴포넌트

저장소에서 `cargo run --locked --example component_notice`로 실제 전송 없이 공지와 모달을 확인한다. `CollapsibleBuilder`에 `CollapsibleItemBuilder`를 1~10개 넣는다. 펼침 상태는 사용자마다 다르고 봇에 이벤트가 오지 않는다. 메뉴는 섹션 옆 또는 한 줄에 버튼과 합쳐 최대 5개까지 놓는다. 그룹 전체를 합쳐 메뉴 하나당 작업은 8개까지다. 메시지 한도 40개에는 접이식 영역과 메뉴, 작업 항목 및 일반 자식이 포함된다. 그룹과 접이식 항목의 외곽 구조는 세지 않는다.

메뉴 동작은 type 26 인터랙션으로 오며 링크에는 응답이 없다. 메뉴를 누를 때와 모달 저장 시 권한을 재확인한다. 색상 선택기는 Label 한 칸을 사용하고 RGB 정수 0~16777215를 받는다. 썸네일은 `ThumbnailBuilder::size`로 다섯 크기를 고른다. 생략하면 반응형 큰 크기다.

## 권한과 검증

서버의 멤버와 역할 권한은 `get_guild_member_permissions`와 `get_guild_role_permissions`로 조회한다. 채널 조회 메서드는 `implicit`에 해당하는 `Option<bool>`을 추가로 받는다. 결과의 permissions 필드에서 비트값을 읽는다. discord-api-docs 5d4d536의 REST 경로 238개와 게이트웨이 디스패치 79개를 모두 매핑했다. 소스 라인 커버리지는 별도 검사한다.
