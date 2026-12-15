# AgentJ の仕組み（開発者向け）

何をするプラグインか、導入と外し方は [README.ja.md](../README.ja.md)（英語版は [README.md](../README.md)）を参照。
ここには、キーの細かい動き、状態とデスクトップの決め方、コードの構成、開発の手順を書く。

## コードの構成

プラグインは1つ（`agentj.exe`）だが、中はデスクトップ用とエージェント用の2つに分けてある。

```
src/
├─ main.rs          起動と引数だけ（2つの部分をつなぐ）
├─ selftest.rs      --selftest（読み取りの確認と preview.html）
├─ lib.rs, protocol.rs   フックの取り決め（ポート、パス、送る項目）。agentj.exe と agentj-hook.exe で共有
├─ bin/agentj-hook.rs    フックから呼ばれ、イベントをプラグインへ送る小さな exe（protocol を使う）
├─ deck.rs          どのキーにも要るもの（画像の送信、並び順、描き直し、アクションの定型 key_action!）
├─ render.rs        描画の共通部品
├─ paths.rs         データとホームの置き場所、JSON の安全な読み書き（AgentJ 自身のファイル。ほかから開けない新しい一時ファイルに元と同じアクセス権を付けて書き、rename で置き換える。追加のデータストリームや暗号化を保てないファイルは書かない。読めないときと、ないときを分ける）
├─ clock.rs         現在時刻
├─ demo.rs          デモモード（スクリーンショット用の架空の表示）と架空のデスクトップ名
├─ win/             Windows API の薄い包み（エージェントのことを知らない）
│  ├─ file.rs       ファイルのアクセス権の写し、追加のデータストリームの有無
│  ├─ window.rs     ウィンドウの一覧、手前のウィンドウ、前面に出す
│  ├─ input.rs      入力の送信（Win+Ctrl+←/→ での切り替えの予備）
│  ├─ uia.rs        UI Automation（ウィンドウ内の文書名の読み取り）
│  └─ time.rs       現地時刻の表示
├─ desktops/        デスクトップ用（エージェントのことを知らない）
│  ├─ mod.rs        仮想デスクトップの読み取りと切り替え
│  ├─ keys.rs       Desktop / Desktop Agents / Desktop Info / ◀ ▶ のキー
│  ├─ paging.rs     Desktop キーのページ（純粋な関数）
│  └─ render.rs     デスクトップのキーの見た目
└─ agents/          エージェント用（デスクトップ側は desktops::get() と、Desktop Agents キーに渡す Occupants の型だけを使う）
   ├─ mod.rs        公開する入口と共有の状態（イベントの受け取り、定期の更新、Refresh）
   ├─ model.rs      Tool、State、View、Detail
   ├─ event.rs      フックのイベントと、それが示す状態
   ├─ session.rs    1つのセッション（根拠、ツール呼び出しと承認の追跡）
   ├─ tracker.rs    全セッションと規則（I/O なし。テストは tracker/tests.rs）
   ├─ listener.rs   フックを受ける HTTP（解析は純粋な関数）
   ├─ names.rs      セッション名と Codex の設定の読み取り
   ├─ store.rs      agents.json の保存と読み込み（古い形式の移行。起動時に読めなければ使わずに始め、最初のセッションが来るまで読み直す。来た後は読まず、別の名前でも残してから保存する）
   ├─ windows.rs    エージェントのウィンドウ（どのアプリか、前面に出す窓、ChatGPT のスレッド）
   ├─ front.rs      手前のウィンドウの履歴
   ├─ layout.rs     キーへの並べ方、ページ、集計キーの移動先の決め方
   ├─ render.rs     AI のキーの見た目
   ├─ hooks.rs      フックの導入（--install-hooks / --uninstall-hooks。ユーザーの設定ファイルは、バックアップの後にその場に書く）
   ├─ prefs.rs      集計キーの設定（prefs.json。読めない間は既定値を見せ、保存しない）
   └─ keys/         AI のキー
      ├─ mod.rs     キーの状態と描画
      ├─ actions.rs 各キーを押したときの動き
      ├─ screen.rs  画面（通常、設定画面、詳細画面）と長押し。純粋な状態機械
      ├─ face.rs    キー画像の組み立て（純粋な関数。描画と --selftest で共有）
      ├─ occupancy.rs デスクトップごとのセッションと、Desktop キーの色にする状態（純粋な関数）
      ├─ detail.rs  詳細画面の中身
      ├─ demo.rs    デモモードとプレビュー用の架空のセッション
      └─ preview.rs --selftest のプレビュー
```

2つを両方知っているのは `main.rs`（起動）、`selftest.rs`、`deck.rs`（描き直しと、Desktop Agents キーを押したときの受け渡し）だけ。2つのプラグインに分けたくなったときは、
`desktops/` と `agents/` をそれぞれ持っていけばよい（`win/` などの共通部分は両方へ）。

規則はできるだけ I/O のない関数に置き、単体テストで守っている（`tracker`、`session`、`layout`、`keys/screen`、
`keys/face`、`keys/occupancy`、`desktops/paging`、`listener` の解析、`names`、`store` の移行、`hooks` の書き換え、`protocol`）。Windows を読む部分と
キーへ送る部分は薄くして、そこから呼ぶ。

キーの表示、アクションの名前と説明（`manifest.json`）、設定画面は、翻訳の手間を減らすためすべて英語にしている。
日本語は README.ja.md とこの文書だけ。

## デスクトップのキー

| アクション | 動き |
|---|---|
| Desktop | 並べた順（上の段から左→右）に、1ページ分のデスクトップを受け持つ。1ページのデスクトップの数は、そのデバイスに置いた Desktop キーの数。番号と、そのデスクトップのエージェントの名前（3つまで）を表示し、背景は先頭のエージェントの色（下の「Desktop キーの色」）。エージェントがいなければデスクトップ名。今いるデスクトップは赤い枠（AI のキーと同じ）。デスクトップが無い枠は消灯。押すとそのデスクトップへ |
| Desktop Agents | k 番目の Desktop Agents キーが、k 番目の Desktop キーのデスクトップにいるセッションを、1つずつ色のタイルで出す（下の「Desktop Agents キー」）。押すと、そのデスクトップでいちばん急ぐセッションのウィンドウへ（AI のキーを押したときと同じ。セッションがいなければデスクトップへ移るだけ）。Desktop キーを置いていないデバイスでは、このキーの数が1ページの数になる |
| Desktop Page Previous / Next | Desktop キーのページを前後へ。Windows のデスクトップは移らない。行き先のページを `n/N` で表示し、無ければ暗い。その向きのページに承認待ち・入力待ち・エラーのセッションがあればオレンジ（AI Page の矢印と同じ） |
| Desktop Info | `現在/総数` と現在の名前。押すと再読み込みし、今いるデスクトップのページに戻る |
| Previous / Next Desktop | 左隣・右隣へ。行き先の名前を表示、端では暗くなる（標準の配置からは外したが、アクションとして残している） |

ページ: デバイスごとに、表示するページを持つ。Windows でデスクトップが切り替わると（キーからでも、ほかの方法でも）、
すべてのデバイスが、そのデスクトップのあるページに移る。ページの矢印でめくったページは、次にデスクトップが
切り替わるか Desktop Info を押すまで保つ。デスクトップが減ってページが無くなれば、最後のページを出す。
古い配置（Desktop キー10個）なら、デスクトップが10個までは1ページで、これまでと同じ表示になる。規則は
`desktops/paging.rs`。

Desktop キーの色: 離れていても見に行くべきデスクトップが分かるよう、そのデスクトップのセッションのうち1つの状態の
色（AI のキーと同じ `agents::render::look`）を背景にし、文字を白にする。選ぶ順は、ユーザーを待っているもの（承認待ち →
入力待ち → エラー）、動いているもの（レビュー中 → 作業中 → バックグラウンド）、返答済み、Stalled?。動いているものを
返答済みより先にするのは、デスクトップは全部のエージェントが終わってから見に行くため。待機だけのデスクトップと、
エージェントのいないデスクトップは色を付けない（緑は返答済みだけの意味）。状態の名前などの文字は足さない。全部の
状態は下の段のタイルに出る。規則は `agents::keys::occupancy`（`Tally::key_state`）。

Desktop キーの名前: デスクトップ名ではなく、そこにいるセッションの名前を出す（何をしているデスクトップかが分かるように）。
色を決めたセッションを先頭に、色の順（待機は最後）、同じ状態どうしではその状態に長くいる順（`occupancy::key_sessions`）。
Claude と Codex で同じ名前は1つにまとめる。1つなら大きく、2つ以上は1行に1つで同じ大きさ（長い名前は「…」で切る）。
キーに収まるのは3行までで（4行にすると実機の 72px のキーで文字が 8px を下回る）、4つ以上なら2つと「+N」
（`desktops::render::NAMES_PER_KEY`）。エージェントのいないデスクトップは、デスクトップ名のまま。

Desktop Agents キー: AI のキーと同じセッション（デスクトップの分かったもの。AI のキーのどのページにあるかによらない）を、
Claude を上、Codex を下の段に、1つずつタイルで出す。いないツールの段は空ける。タイルの色は AI のキーの状態の色と同じ定義
（`agents::render::look`）から取る。暗い状態（作業中・レビュー中・バックグラウンド・Stalled?）は、その状態の文字の色で
枠を描く。待機は、緑を返答済みだけの意味にするため、暗いタイルに緑の枠。承認待ち `!`、入力待ち `?`、エラー `×`、
返答済み `✓` の印を付け、色の近い承認待ちと入力待ちも見分けられるようにする。1つの段に出すのは4つまでで、それより多い
ときは3つと `+N`。並びは急ぐ順（承認待ち → 入力待ち → エラー → 返答済み → Stalled? → レビュー中 → 作業中 →
バックグラウンド → 待機）なので、出しきれないときも対応の要るものが残る。タイルを作るのは `agents::keys::occupants`、
描くのは `desktops::render::agents` で、`desktops` はセッションのことを知らない。

デスクトップの追加・削除・名前変更・切り替えは自動でキーに反映される（winvd の変更通知と、3秒ごとの再読み込み）。

おすすめの配置（3×5。`layout/Default.json`）:

```
[Desktop] [Desktop] [Desktop] [Desktop] [Desktop]   ← 1ページに5つのデスクトップ
[Agents ] [Agents ] [Agents ] [Agents ] [Agents ]   ← 上のキーのデスクトップのセッション
[  AI   ] [ n/N  ] [ 頁◀  ] [Refresh] [ 頁▶  ]
```

左下の「AI」は、OpenDeck 付属の Starter Pack の「Switch Profile」で、下の AI プロファイルへ切り替える。ページの
◀ ▶ は AI プロファイルの ◀ ▶ と同じ位置に置き、その間は AI Refresh（AI プロファイルと同じアクション）にする。

## AI のキー（Claude Code / Codex の状態）

おすすめの配置（3×5。`layout/AI.json`）:

```
[Claude] [Claude] [Claude] [Claude] [Claude]
[Codex]  [Codex]  [Codex]  [Codex]  [Codex]
[Desktops] [Refresh] [◀]   [Summary] [▶]
```

縦は上が Claude・下が Codex、横はデスクトップ番号の順。セッションのあるデスクトップが左から1列ずつ使い、
同じデスクトップの Claude と Codex は上下に並ぶ（同じツールが1つのデスクトップに2つあれば2列使う。
セッションの無いデスクトップは列を使わない）。5列に入りきらないときは ◀ ▶ でページを切り替える
（1つのデスクトップがページをまたがないように、収まらない列は次のページへ送る）。

AI Session キーは、キーの設定（`"tool": "claude"` / `"codex"`）で受け持つ段を決め、各段の k 番目のキーが k 列目になる。
ツールを選んでいない AI Session キーには、段の無いツールのセッション（どのキーも選んでいなければ全部）を順に並べる。

| アクション | 動き |
|---|---|
| AI Session | 動いているセッションを1キーずつ。左上にツール名、右上にデスクトップ番号、中央にセッション名、下に状態と経過時間。今表示しているデスクトップのセッションは赤い枠で囲む。押すとそのデスクトップへ移り、そのセッションのウィンドウを前面に出す（下の「ウィンドウを前面に出す」）。長押し（0.6秒）で詳細画面 |
| AI Summary | 要対応（承認待ち・入力待ち・エラー）／返答済／作業中の数（全ページ分）。押すと、対応を待っているセッションのデスクトップへ移り、そのセッションのウィンドウを前面に出す（承認待ち→入力待ち→エラー→返答済みの順、同じ状態なら長く待たせている順。1つのデスクトップに何人も待っていれば、いちばん先のセッションのウィンドウ）。10秒以内に続けて押すと次の対象へ進み、最後まで行くと先頭に戻る。移動先のセッションが別のページにあれば、キーのページもそこへ切り替える。対象が無ければ OK のマークだけ。長押し（0.6秒）で、移動先にするツールを選ぶ設定画面を開く |
| AI Refresh | 名前とウィンドウを今すぐ読み直し、閉じたと見られるセッションを消して、全キーを描き直す。押したあと5秒ほど「N cleared」／「None closed」を表示 |
| AI Page Previous / Next | 前／次のページへ。行き先のページ番号（例 `2/3`）を表示し、その先に要対応のセッションがあれば橙。ページが1つなら暗い |

集計キーの設定画面: 集計キーを長押しすると、AI Session キーがその場でチェックボックスに変わる（プラグインからは
プロファイルを切り替えられないので、今あるキーの上に描く）。Claude の段の先頭が「Claude」、Codex の段の先頭が
「Codex」で、押すたびに「Jump: on」／「Jump: off」が切り替わる。集計キー（× の表示）を押すか、20秒触らなければ閉じる。
選べるのは集計キーの移動先だけで、キーに出す数や各セッションキーの動きは変わらない。

セッションの詳細画面: AI Session キーを長押しすると、そのデバイスの AI Session キーが、押したセッションの詳細に
変わる（設定画面と同じく、今あるキーの上に描く）。キーの順に次のとおり（11番目以降は消灯）。

```
[ツール名とセッション名] [状態・経過時間・始まった時刻] [Desktop 番号と名前] [Folder]    [Placed by]
[Jump]                   [Hide]                         [Background]        [Approvals] [Last event]
[→Default]               [消灯]                         [消灯]              [消灯]      [Close ×]
```

3段目は AI Session キーではないキーで、詳細画面の間は右下の次ページのキーが閉じるボタンになり、Refresh、
前ページのキー、集計キーは消灯して押しても何もしない。プロファイル切り替えキーは OpenDeck 付属なので変わらない。
状態のキーは、セッションのキーと同じ色で状態を大きく描き、経過時間と、その状態になった時刻（Windows の
タイムゾーンでの時:分）を添える。

- Placed by: デスクトップを何で決めたか。`App window`（エージェントのアプリ）、`Terminal`、`Claude namesake`
  （同じ名前の Claude セッションのデスクトップを借りている Codex）、`Unknown`（以前の記録）
- Background: バックグラウンド処理の種類と数（例 `monitor ×3`）。Background の状態のときだけ
- 操作のキーはアイコンで描く。Jump（画面と矢印）はそのデスクトップへ移動、Hide（斜線の入った目）はキーから外す、
  次ページのキーの Close（×）は閉じる。Jump と Hide は押すと画面も閉じる。20秒触らなければ閉じ、プロファイルを
  離れても閉じる。次ページのキーを置いていない配置では、Jump、Hide、20秒の自動クローズで閉じる
- Hide は AI Refresh が閉じたセッションにするのと同じ扱い（終了とみなす）で、セッション自体には何もしない。
  何か動きがあればすぐ戻る。ただし未読の返答済みは次に入力するまで戻らない。ログに `hidden by hand` と書く
- 詳細画面を開いた長押しの指を離しても、その位置のキーは押されたことにならない

状態の表示と色:

| 状態 | キーの表示 | 色 |
|---|---|---|
| 承認待ち | Approve | 橙 |
| 入力待ち | Input | 黄土 |
| エラー | Error | 赤 |
| 返答済み | Answered | 緑 |
| 作業中 | Working | 黒（目立たせない） |
| バックグラウンド処理中（Claude Code） | Background | 青みのある黒 |
| 自動審査中 | Reviewing | 黒に近い灰 |
| 待機中 | Idle | 緑 |
| 15分音沙汰なしの作業中 | Stalled? | 灰 |

状態のあとに経過時間（`now`、`5m`、`2h`、`3d`）を付ける。要対応（集計キーの「Needs you」）に数えるのは
承認待ち・入力待ち・エラーだけ。集計キーの「Working」には、作業中・自動審査中・バックグラウンド処理中を数える。

## フック

- `agentj.exe --install-hooks` が `~/.claude/settings.json` と `~/.codex/hooks.json`（`CODEX_HOME` があればその下）に、
  プラグインフォルダーの `agentj-hook.exe` を非同期フックとして追記する。足したり外したりするのは agentj-hook の
  ハンドラーだけで、同じグループにある他のコマンドも、ファイルの中のキーの順番も残す。内容が変わるときだけ
  書き換え、元ファイルは `.bak-<時刻>` として残す。外すときは `--uninstall-hooks`
- agentj-hook.exe は必要な項目だけを 127.0.0.1:47811 のプラグインへ送り、常に何も出力せず終了コード 0。
  プロンプトやツールの入力は送らず、ツールの入力はそのハッシュ値だけを送る（どのツール呼び出しの承認要求かを
  見分けるため）。OpenDeck が動いていなくても、エージェントの動作には影響しない
- Codex はフックを承認するまで動かさない（アプリは「Settings > Hooks」、CLI は `/hooks`）。フックの内容が
  変わるたびに承認し直す
- フックのコマンドは、各エージェントがそれを渡すシェルの書き方で書く。Claude Code は POSIX シェル（Git Bash）、
  Codex は PowerShell。パスに空白などがあるときだけ引用符で囲み（PowerShell では `& '...'`）、ふつうのパスは
  そのまま書く（コマンドが変わると Codex の承認がやり直しになるため）

## 状態とデスクトップの決め方

- 非同期フックは届く順番が保証されないので、状態はフック内で取った時刻で判断する。終了したセッションへ
  遅れて届いたイベントでは復活させず、再開後に届いた古い終了イベントでは消さない
- 承認待ちはツール呼び出しごとに持ち（承認要求とツール呼び出しは、ツール入力のハッシュ値で結び付ける）、
  次のどれかで決着とみなす。並列の別のツールが終わっても消えない
  - その呼び出しが終わった（`PostToolUse` / `PostToolUseFailure`）
  - ターンかバッチが終わった（`Stop`、`StopFailure`、`Interrupt`、`SessionStart`、`UserPromptSubmit`、
    `PostToolBatch`）。この時刻より前の承認要求は、あとから届いても数えない
  - Codex だけ: 承認要求から1秒より後に、別のツール呼び出しが始まった。Codex は拒否したときに何も送らないが、
    モデルはバッチの呼び出しがすべて戻るまで次の一手を打たない。同じバッチの呼び出しはほぼ同時に始まるので、
    それでは決着にしない
  - Claude Code の「承認待ちのまま約6秒」の通知（`permission_prompt`）は、どの呼び出しのものか分からないので、
    バッチかターンの終わりまで残す
  「承認された」を知らせるフックはどちらにも無いので、承認後に長く動くツールは終わるまで承認待ちのままになる
- バックグラウンド処理中（Claude Code だけ）: Claude Code の `Stop` は、まだ動いているバックグラウンドの作業
  （シェル、サブエージェント、Monitor など）を `background_tasks` で渡す。agentj-hook はその種類と状態だけを
  送り（コマンドや説明は送らない）、1つでもあればその `Stop` を返答済みではなく「Background」にする。作業が
  終わると Claude Code は自分でターンを始め（`UserPromptSubmit` も来る）、作業中に戻る。このプロンプトは
利用者が打ったものではないので、そのときの最前面のウィンドウからデスクトップを記録しない。待つ間はフックが来ないので
  「Stalled?」にはせず、AI Refresh でも消さない。予約した処理（`session_crons`、`/loop` など）は何時間も
  待つことがあるので数えない。この項目の無い古い Claude Code と Codex では、これまでどおり返答済みになる
- Codex の自動審査（`~/.codex/config.toml` の `approvals_reviewer = "auto_review"` / `"guardian_subagent"`）
  では、承認要求は利用者ではなく審査役に回る。フックからは見分けられないので、この設定のときは
  「自動審査中」と表示して要対応に数えない。2分たっても解決しなければ承認待ちに切り替える（アプリが
  スレッドごとに審査役を変えている場合に見落とさないため）
- セッション名: Claude は会話記録の `custom-title`（最初の1回はファイル全体、以後は増えた分だけ読む）、
  Codex は `~/.codex/session_index.jsonl`（Codex の自動承認レビュー用スレッド「Guardian review」は表示しない）
- デスクトップ: Claude はセッション名と同じタイトルの Claude ウィンドウの位置（同じタイトルのウィンドウが
  別々のデスクトップにあるときは決めつけず、記録済みのまま）。タイトルが「Claude」だけの
  ウィンドウが1つ、名前の合うウィンドウが無いセッションが1つなら、その2つを結び付ける。
  どちらも、プロンプトを送ったころに Claude / ChatGPT / ターミナルが最前面にあれば、そのデスクトップを記録。
  フックは送信の少しあとに届く（Codex は 1.5〜2 秒後）ので、届いた瞬間ではなく、最前面のウィンドウの
  履歴（250 ms ごとに確認、30 秒分）から、送ったころに最前面だったものを優先して選ぶ。ただし
  - 根拠の強さを記録しておき、弱い根拠では強い根拠で決めたデスクトップを動かさない。エージェント自身のアプリ
    （プロンプトを送ったアプリのウィンドウ、セッション名のウィンドウ）が強く、ターミナルは弱い。ターミナルは
    エージェントと関係のないもの（SSH やビルド）であることも多いため。ターミナルだけで動く CLI のセッションは、
    ターミナルに付いて動く
  - Claude Code では、作業中に送ったメッセージは順番待ちになり、フックが届くのは渡されたとき（その間に別の
    デスクトップへ移っていることが多い）なので記録しない。Codex は送ったときに受け取るので、作業中でも記録する
  - 最前面が別のセッション名のウィンドウなら記録しない
  - セッションの開始（`SessionStart`）は、理由（startup、resume、compact など）をログに書く
  ChatGPT のウィンドウ名はどれも「ChatGPT」で見分けられない。AI Refresh を押したときだけ、UI Automation で
  各 ChatGPT ウィンドウの中身を読み、表示中の会話（名前がスレッド名の Document 要素）からスレッドを特定して、
  そのデスクトップに置き直す（アプリのウィンドウなので強い根拠）。読むと ChatGPT アプリがアクセシビリティ用の
  情報を更新し続けて少し重くなりうるので、3秒ごとの読み直しでは使わない。`--selftest` でも読んだ結果を出す。
  まだ記録が無い Codex スレッドは、同じ名前の Claude セッションのデスクトップを使う（同名が別々のデスクトップに
  あるときは使わない）
- ウィンドウを前面に出す: デスクトップを決めたウィンドウ（プロンプトを送ったウィンドウ、セッション名のウィンドウ、
  AI Refresh で見つけた ChatGPT のウィンドウ）のハンドルをセッションに覚えておく（デスクトップと同じく、弱い根拠
  では強い根拠のものを置き換えない）。セッションのキー、詳細画面の Jump、集計キーを押すと、デスクトップを切り替え、
  切り替わったのを待ってから（最大1.5秒、そのあと 150 ms 置く。Windows は切り替え時にそのデスクトップで最後に
  使ったウィンドウを前面に出すため）、そのデスクトップにあるウィンドウを次の順で探して前面に出す。最小化されて
  いれば元に戻す
  1. セッション名がタイトルのアプリのウィンドウ（Claude）
  2. 覚えておいたウィンドウ。まだ開いていて、まだエージェントのアプリかターミナルのもの（閉じたウィンドウの
     ハンドルは別のプログラムに使い回されうる）
  3. Claude だけ: タイトルが「Claude」だけのウィンドウ
  4. そのツールのアプリのウィンドウのうち、いちばん手前のもの（ChatGPT はどれも「ChatGPT」なので、ここで決まることが多い）
  Windows は直前に入力を受けたプログラムにしか前面を渡さないので、前面に出す直前に何も動かないマウス入力を
  `SendInput` で送ってから `SetForegroundWindow` を呼ぶ。結果はログに `window to the front (done)` /
  `(refused)` / `no window of it on its desktop` と書く
- デスクトップが分からないセッションは、キーにも集計にも出さない（押しても移動できないため）。プロンプトや
  ウィンドウで分かった時点で出る。出していないセッションは、顔ぶれが変わるたびにログへ
  `not shown, desktop unknown: [...]` と書く
- 閉じたセッション: 終了のフック（`SessionEnd`）が届けば消える。届かずに残ったものは、12時間たつか
  AI Refresh キーを押すと消える。消えたセッションの名前とデスクトップは12時間覚えておき、再開されたら
  引き継ぐ（アプリの再起動で Codex のデスクトップが不明に戻らないようにするため）。AI Refresh は、
  要対応・作業中・自動審査中のセッションは残し、それ以外を次のように判定する（間違って消しても、生きていれば
  次のフックで戻る。ただし未読の返答済みは次に入力するまで戻らない）
  - Claude: セッション名と同じタイトルのウィンドウが無く、記録したデスクトップに「Claude」だけの
    ウィンドウも無ければ消す。ターミナルで動かしている Claude Code はウィンドウで判定できないので、
    作業中でなければ消える
  - Codex: どの ChatGPT ウィンドウもそのスレッドを表示していなければ消す（UI Automation で読んだ表示中の
    スレッドで判定。ChatGPT アプリで別のスレッドに切り替えたものも消える）。表示中のスレッドが読めなかった
    ときは、記録したデスクトップに ChatGPT のウィンドウが無ければ消し、デスクトップが不明なら30分動きが
    無ければ消す

## 置き場所

| もの | 場所 |
|---|---|
| プラグイン本体（`agentj.exe`、`agentj-hook.exe`、画像、設定画面） | `%APPDATA%\opendeck\plugins\io.github.mega-gorilla.agentj.sdPlugin\` |
| セッションの記録 `agents.json`、集計キーの設定 `prefs.json` | `%LOCALAPPDATA%\AgentJ\` |
| ログ `agentj.log`（1つ前の起動分は `agentj.prev.log`） | `%LOCALAPPDATA%\AgentJ\` |
| OpenDeck のログ | `%LOCALAPPDATA%\opendeck\logs\OpenDeck.log` |

記録と設定をプラグインのフォルダーに置かないのは、OpenDeck がプラグインの更新時にフォルダーごと入れ替えるため。

起動時に `agents.json` を読めない（ほかのプログラムが開いたまま、または壊れている）と、保存されていたセッションなしで始める。最初のセッションが来るまでは読み直し、読めればそれを使う。来た後は読まず、上書きする前に同じファイルを `agents.json.unread-N` という名前でも残す（ログに出る）。中身を使いたいときは、OpenDeck を止めてから、今の `agents.json` を使っていない別の名前に変えて残し、`agents.json.unread-N` を `agents.json` に名前を変えて戻す。

## 仕組み

- Rust 製の単体 exe。OpenAction（Stream Deck SDK 互換）の Rust ライブラリ `openaction` で OpenDeck とつながる
- 切り替えは `winvd`（Windows の非公開 COM を使うライブラリ）
- 直接切り替えに失敗したときは Win+Ctrl+←/→ を送って1つずつ移動する
- キー画像は SVG を data URL で送る（共通部品は `src/render.rs`、見た目は `src/desktops/render.rs` と `src/agents/render.rs`）

## 開発

```powershell
cargo fmt --check                       # 整形（rustfmt.toml）
cargo clippy --locked --all-targets -- -D warnings
cargo test --release                    # 並べ方・状態の決め方・画面の移り変わり・フックの書き換えなどの単体テスト
.\target\release\agentj.exe --selftest  # 読み取りだけ確認。preview.html にキーの見た目を書き出す
pwsh tools\package.ps1                  # ビルドして dist\ にプラグインフォルダーと配布用 zip を作る
pwsh tools\outside.ps1 tools\deploy.ps1 # dist\ の中身を OpenDeck のプラグインフォルダーへ入れて、OpenDeck を起動し直す
pwsh tools\outside.ps1 tools\deploy.ps1 -ApplyLayout   # layout\ の全プロファイル（Default / AI）も上書き（旧ファイルは .bak-日時 で残る）
pwsh tools\make-layouts.ps1             # layout\*.json を作り直す
```

GitHub Actions（`.github/workflows/ci.yml`）が main への push と pull request のたびに、windows-latest で整形、clippy、テストを確かめる。

`deploy.ps1` は、利用者が zip を入れたときと同じ形（実フォルダーへのコピー）で入れる。経過は `dist\deploy.log` に書く。失敗時は終了コード 1 を返し、
OpenDeck は起動し直す。`-ApplyLayout` は15キー（3×5）の機種用で、OpenDeck が止まっている間にプロファイルを書く
（OpenDeck はプロファイルをメモリに持っているので、動いている間に書いても上書きされる）。

### デモモード（README のスクリーンショット）

`%LOCALAPPDATA%\AgentJ\demo` というファイルがある間、キーは架空の表示になる（`src/demo.rs`）。

- デスクトップのキー: デスクトップ名を位置に応じた架空の名前（web-app、api、docs…）に置き換える（エージェントのいるデスクトップは、架空のセッションの名前）
- AI のキー: 実際のセッションの代わりに `src/agents/keys/demo.rs` の `SAMPLES` を、今あるデスクトップに割り当てて表示する

デスクトップの切り替えやフックの受け取りはそのまま動くので、実名を出さずに本物の OpenDeck の画面を撮れる。
ファイルの有無はキーを描くたびに確かめるので、プラグインを起動し直さなくても、次の描き直しで切り替わる。

```powershell
# Claude アプリ内からは outside.ps1 経由で（MSIX の私用コピーに書かれないように）
New-Item "$env:LOCALAPPDATA\AgentJ\demo"      # 入れる
Remove-Item "$env:LOCALAPPDATA\AgentJ\demo"   # 戻す
```

README の `docs/screenshot-agents.png`（AI のプロファイル）と `docs/screenshot-desktops.png`（デスクトップの
プロファイル）は、デモモードの OpenDeck のウィンドウのキーの部分で、`tools\screenshot.ps1` で撮る。

```powershell
pwsh tools\outside.ps1 tools\screenshot.ps1                                   # Default → docs\screenshot-desktops.png
pwsh tools\outside.ps1 tools\screenshot.ps1 -ProfileName AI -Image docs\screenshot-agents.png
```

OpenDeck の画面は Tauri の WebView2 なので、環境変数 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` で
`--remote-debugging-port` を付けて起動し直し、DevTools Protocol でプロファイルを選び（ウィンドウの Profile の一覧を
選ぶのと同じ）、キーの格子（`[role=rowgroup]`）だけを `Page.captureScreenshot` で撮る。クリックしないので、どの
ウィンドウが前にあっても撮れる。デモモードは撮る間だけ入れ、終わったら、デモモード・表示していたプロファイルを元に
戻し、ポートを開けずに（トレイだけで）起動し直す（失敗したときも）。ポートは 127.0.0.1 だけだが、開いている間は
このコンピューターのどのプログラムからも OpenDeck を操作できる。経過は `dist\screenshot.log`。
OpenDeck を止める処理は `deploy.ps1` と共通（`tools\opendeck.ps1`）。GitHub のソーシャル
プレビュー `docs/social-preview.png` は `pwsh tools\make-social-preview.ps1` で作る（Edge か Chrome の
ヘッドレスで SVG を PNG にする）。リポジトリの Settings > Social preview から手で登録する。

### Claude デスクトップアプリから作業するときの注意

Claude アプリは MSIX パッケージなので、アプリ内から起動したプロセスが `%APPDATA%` / `%LOCALAPPDATA%` に書くと
`%LOCALAPPDATA%\Packages\Claude_*\LocalCache\` の私用コピーに振り替えられ、OpenDeck からは見えない
（読むだけなら本物が見える）。

- OpenDeck の再起動や `%APPDATA%\opendeck` への書き込みは `tools\outside.ps1` 経由（WMI で起動するとパッケージの外で動く）
- OpenDeck をアプリ内から直接起動しない（空の設定で別の OpenDeck が立ち上がる）

### ボタンは反応するのに何も表示されないとき

OpenDeck はキーの画像を内蔵のウィンドウ（WebView2）で描いて本体へ送る。このウィンドウがうまく立ち上がらないと、
入力は動くのに表示だけが出ない。OpenDeck を起動し直すと戻る。強制終了の直後に起動し直したときに一度起きたので、
deploy.ps1 は古い WebView2 のプロセスが消えるのを待ってから起動する。

### キーが「!」になるとき

OpenDeck は、画像を読み込めなかったキーに「!」を描く。ファイルを指す画像は内蔵サーバー（127.0.0.1:57118）経由で
読むが、このサーバーは絶対パスで、かつ設定フォルダー（`%APPDATA%\opendeck`）の中にあるファイルしか返さない。

- プラグインが自分で画像を送るキー（Desktop、AI Session など）は data URL なので影響しない
- プロファイルに画像を書くキー（プロファイル切り替えキー）は、`tools\make-layouts.ps1` が SVG を data URL で埋め込む
- プラグインフォルダーをジャンクションやシンボリックリンクで別の場所へつなぐと、リンク先で判定されて
  「設定フォルダーの外」になり、アイコンと設定画面が読めなくなる。実フォルダーとして置く
