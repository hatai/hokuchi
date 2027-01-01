# 変更履歴

[English](CHANGELOG.md)

hokuchi は[セマンティックバージョニング](https://semver.org/lang/ja/)に従います。v1.0 より前は、マイナーバージョンで API が変わることがあります。両版のバージョンは同じです。

## 0.2.0（未リリース）

### 追加

- ハンドラーで状態を共有し、ミドルウェアから同じリクエストのハンドラーに値を渡せるようにしました。どちらも型は自分で決めます。`App<State, Vars>`、`App::with_state`、`Context::state`、`Context::vars` を使います。状態を持つアプリにマウントするアプリは、`App::without_state` で作ります。Rust 版では、サーバーのすべてのスレッドが 1 つの状態を共有します。Blood 版ではスレッドごとにアプリがあるため、状態もスレッドごとに別になります。
- `Error::http` で、クライアントに返すステータスとメッセージを持つエラーを作れます。`with_cause` はログに残す原因を、`with_response` は別のレスポンスを付けます。
- `Problem` と `problem_details` で、エラーを `application/problem+json`（RFC 9457）の形式で返せます。
- `Context::valid` は、パス、クエリ、ヘッダー、URL エンコードのフォーム、JSON オブジェクトを型付きの値として読みます。入力が誤っていれば、クライアントはステータス 400 と、誤った値の一覧を受け取ります。`Context::valid_or` では、独自のエラーを返せます。
- `Accept` が、`Accept`、`Accept-Language`、`Accept-Encoding` を読みます。`best` は、クライアントが望む形式、言語、圧縮方式を選びます。`vary` は、`Vary` にヘッダーの名前を加えます。
- Rust 版：`gzip` で、データを gzip 形式に圧縮できます。Blood 版では `std.compress.gzip` を使います。サーバーがレスポンスを自動で圧縮する機能は、まだありません。
- ミドルウェア `detect_language` が、パス、クエリ、Cookie、`Accept-Language` を決めた順に調べ、クライアントの言語を判定します。
- Rust 版：`Base64` で、バイト列を base64 のテキストに変換し、元に戻せます。標準と URL 用の文字を選べ、パディングの有無も選べます。選んだ種類の形式に正確に従わないテキストは拒否します。Blood では、同じ種類がある `std.enc.Base64` を使います。
- ハンドラーで、トークン、セッション ID、nonce のためのランダムなバイト列を得られるようにしました。Rust 版の `random_bytes` は、Linux、macOS、Windows で、OS から受け取ります。Blood 版の `Context.random_bytes` は、新しい設定 `AppOptions.random_seed` から計算します。この設定には、`main` が OS から受け取ったランダムなバイト列を入れます。そのため、権限 `.Random` が必要なのは、利用者自身のプログラムだけです。OS から受け取れない場合やシードがない場合は、どちらもエラーを返します。
- Rust 版：`Sha1`、`Sha256`、`Sha384`、`Sha512` で、ハッシュを計算できます。データは少しずつ渡すこともできます。Blood では、`std.crypto` にある同じ名前の型を使います。どちらの実装も、セキュリティの監査を受けていません。
- Rust 版：`HmacSha256`、`HmacSha384`、`HmacSha512` で、秘密の鍵を使ってデータに署名できます。署名は `verify` で確かめます。`constant_time_eq` は 2 つの秘密の値を比べます。かかる時間から、どこが違うかは分かりません。Blood では、`std.crypto` にある同じ機能を使います。どちらの実装も、セキュリティの監査を受けていません。
- `Response::set_signed_cookie` で Cookie に署名し、`Request::signed_cookie` で、クライアントが書き換えていない場合だけ値を受け取れます。鍵は `CookieKeys` に入れます。古い鍵も受け付けるため、全員をログアウトさせずに鍵を交換できます。署名しても、値は隠れません。
- `Context::log` で、レベルとフィールドを持つ記録をログに残せます。残すレベルは `AppOptions::log_levels` で決め、プログラムの部分ごとにも変えられます。ログはテキストか JSON で標準エラー出力に書き出し、リクエストはその完了を待ちません。Rust 版では、`App::log_to` とトレイト `LogOutput` で別の出力先に送れます。Blood 版ではサーバーが `std.Log` に渡し、レイヤー `hokuchi.StderrLog` が書き出します。
- Rust 版：`App::log_with` とトレイト `LogBridge` で、`log` や `tracing` などのログのライブラリに記録を渡せるようにしました。記録はリクエストのスレッドで届くため、そのときの span に入ります。レベルもライブラリが決めます。
- クライアントに詳細を返さないエラーの原因を、ログに残します。
- ミドルウェアを追加しました。`logger` はリクエストごとにログを残し、`request_id` はリクエストに ID を付けます。`server_timing` は処理ごとの時間をクライアントに伝え、`cors` は別のオリジンのページにアプリの利用を許可します。`body_limit` は大きすぎる本文を拒否し、`trim_trailing_slash` と `append_trailing_slash` は存在するほうのパスにリダイレクトします。
- ミドルウェア `secure_headers` で、ブラウザのユーザーを守るヘッダーを設定できます。初期値は Hono と同じです。それぞれの値は `SecureHeaders` で変更できます。
- `some`、`every`、`except` でミドルウェアを組み合わせ、「どれか 1 つが許可すればよい」などの規則を作れます。
- ミドルウェア `basic_auth` でユーザー名とパスワードを、`bearer_auth` でトークンを求められます。どちらも一覧と比べるか、関数で確かめます（`basic_auth_with` と `bearer_auth_with`）。
- ミドルウェア `csrf` で、別のサイトのページがユーザーの名前で送るリクエストを拒否できます。
- Rust 版：ミドルウェア `timeout` で、待ち時間が長すぎるハンドラーを止められます。`hokuchi_runtime::sleep` と `timeout` の Future を `Send` にしたため、ハンドラーの中でも使えます。
- Blood 版：`Context.call` で、データベースなど、サービスを必要とするパッケージをハンドラーから呼び出せるようにしました。呼び出しを行うコードは、`Server.run_with_calls` が専用のタスクで動かします。ミドルウェアでは `Context.call_before` と `Context.call_after` を使います。
- アプリのオプション `method_override` で、フォームから `PUT`、`PATCH`、`DELETE` を送れます。
- サーバーの設定 `ServerOptions` で、制限時間、リクエストの大きさの上限、同時に開ける接続の数を変更できるようにしました。接続の数には、これまで上限がありませんでした。今後は、すべてのスレッドを合わせて 10,000 までです。それ以上のクライアントは、接続が 1 つ終わるまで待ちます。
- SIGTERM と SIGINT（Ctrl+C）を受けたサーバーが、処理中のリクエストを終えてから止まるようにできます。Rust 版では `Server::run_until_signal` を使います。シグナルを扱うコードには権限 `.Process` が必要なので、Blood 版では新しいパッケージ `hokuchi_signals` を使います。
- `Context::files` でフォルダーのファイルを、`Context::file` で 1 つのファイルを送れるようにしました。クライアントは、`Range` でファイルの一部だけを求められます。Blood 版では、権限 `.Fs` が必要なので、新しいパッケージ `hokuchi_files` がファイルを読みます。`safe_path` は、リクエストのパスを、フォルダーの外に出ないパスに変えます。`FileOptions` で、シングルページアプリの配信と `Cache-Control` の設定ができます。このヘッダーは `CacheControl` で作ります。`Context::download` は、ブラウザーが保存するファイルを送り、`attachment` は、どの名前からも安全なヘッダーを作ります。ランタイムの `unblock` は、スレッドを止める関数を別のスレッドで実行します。
- Unix ソケットで待ち受けられるようにしました。Rust 版では `Server::bind_unix`、Blood 版では新しいパッケージ `hokuchi_unix` を使います。このパッケージには権限 `.Fs` が必要です。
- サーバーが Windows でも動作し、Ctrl+C でも止まります。Rust 版には Windows 11 か Windows Server 2022 以降が必要です。Blood の Windows 対応は実験的なものです。
- WebSocket のクライアントのバイト列を、通信なしでメッセージに変えられるようにしました。分割されたメッセージをつなぎ、メッセージの大きさを制限し、RFC 6455 が禁じるものを拒否します。WebSocket を開くリクエストに応答する関数もあります。サーバーはまだ WebSocket を開けません。
- リクエストの `remote` から、クライアントのアドレスとポートを読めます。Blood 版のサーバーは、C の関数を呼び出す新しいパッケージ `hokuchi_remote` でアドレスを調べます。
- リクエストの `client_ip` はクライアントのアドレスを、`is_https` は HTTPS を使ったかどうかを返します。アプリのオプション `trusted_proxies` を使うと、`Forwarded` や `X-Forwarded-For` などのヘッダーを、`AddressRange` で指定したプロキシからだけ読みます。
- `Context::stream` で、ハンドラーがレスポンスの本文を作りながら少しずつ送れるようにしました。クライアントが遅い間は作る側も待ち、クライアントが接続を閉じると止まります。テストでは、`Response::collect`（Blood 版では `App.collect`）で本文全体を受け取れます。
- `SseEvent` を追加しました。ブラウザーの `EventSource` が受け取る Server-Sent Events のイベントです。`Context::stream_events` のプロデューサーから `BodyWriter::write_event` で送ります。どの値からも、別のフィールドやイベントは作れません。プロデューサーが待っている間、サーバーは 15 秒ごとにコメントを送り、プロキシが接続を閉じるのを防ぎます。この時間は `ServerOptions::comment_time` で変えられます。`Context::last_event_id` で、ブラウザーの接続がどのイベントの後で切れたかが分かります。Blood 版では、`BodyWriter.wait` で、本文を終わらせずに待てます。
- ランタイム：`channel` で、ハンドラー、タスク、スレッドの間で値を渡せるようにしました。送信側はいくつでも作れ、受信側は 1 つです。容量に上限があり、いっぱいの間は送信側が待ちます。Blood 版では `std.sync.Channel` が同じ役割を果たしますが、ハンドラーからはまだ使えません。
- ランタイム：`Broadcast` で、1 つのメッセージを複数の受信側に送れるようにしました。送信側は待たず、遅い受信側は受け取れなかったメッセージの数を知ることができます。Blood 版にも `Broadcast` がありますが、メッセージを待つことはできません。
- `App::stream_requests` で指定したパスでは、ハンドラーがリクエストの本文を少しずつ読めるようにしました。この本文には上限がなく、クライアントが送る前に拒否することもできます。`Context::read` は届いた部分を順に返し、`Context::collect` は上限を決めて本文全体を読みます。Blood 版では、どちらもレスポンスを作る関数を受け取ります。
- `Context::multipart` で、ファイル付きのフォーム（`multipart/form-data`）を読めるようにしました。ファイルの内容は少しずつ受け取れます。`MultipartLimits` で、パートの数、1 つのパートの大きさ、フォーム全体の大きさを制限します。

### 変更

- Rust 版：`Request` にフィールド `stream` と `remote` を加えました。フィールドをすべて書いて作るコードでは、これらのフィールドを足すか、`Request::new` を使ってください。
- Rust 版：`serve` は、SIGTERM か SIGINT を受けると、処理中のリクエストを終えてから戻ります。2 回目のシグナルを受けると、すぐにプロセスを終了します。`Server::run` は、これまでどおりシグナルに触れません。
- Blood 版：ハンドラーは `move c` の代わりに `mut c` を受け取り、ミドルウェアは `next.run(mut c)` を呼びます。クロージャは `{ move c => ... }` ではなく、`{ c => c.text("Hello") }` のように書きます。
- Blood 版：`App.request` には `mut` のアプリが必要です。
- Blood 版：`App` と `Context` は `clone` で複製できなくなりました。コンテキストを複製すると、同じランダムなバイト列がもう一度できてしまうためです。
- Blood 版：サーバーには `hokuchi.StderrLog(.Text)` や `std.Log.Null` など、`std.Log` のレイヤーが必要です。また、hokuchi に機能 `.Stdio` の許可が必要です。
- Blood 版：サーバーには、ファイル用とクライアントのアドレス用のレイヤーも必要です。どちらも使わないアプリでは、両方をまとめた `hokuchi.Defaults` を使います。ほかのアプリでは、`hokuchi_files.Live` か `hokuchi.NoFiles` と、`hokuchi_remote.Live` か `hokuchi.NoAddresses` を指定します。
- エラーがステータスを持つ場合、`on_error` はそのステータスから始まります。

## 0.1.1（2026-12-31）

### 修正

- Blood 版：hokuchi をインストールしたプログラムをコンパイルできるようにしました。サーバーがスレッドに使う機能 `.Scheduler` を、パッケージ自身が許可していませんでした。そのため、0.1.0 をインストールしたプログラムは、すべて Blood に拒否されていました。`blood pkg add` に `--caps=Scheduler` を、または `Dep` の `caps` に `.Scheduler` を加えてください。

Rust 版に変更はありません。

## 0.1.0（2026-12-30）

最初のバージョンです。片方の版だけの機能はそう書いています。それ以外は、Rust の crate と Blood のパッケージの両方で動作します。

### アプリ

- HTTP メソッドごとのハンドラーと、複数のメソッドやパス、すべてのメソッドをまとめて受けるハンドラー。
- パラメーター（`/posts/:id`）、省略可能なパラメーター（`/posts/:id?`）、パターン（`/posts/:id{[0-9]+}`）、ワイルドカード（`/files/*`）を使えるルート。
- ハンドラーの前後で動くミドルウェア、エラーのハンドラー、ルートがないときのハンドラー。
- パスの下への別のアプリのマウント、ベースパス、末尾の `/` を無視する設定。
- ホスト名ごとのルートと、許可するホスト名の指定。
- `ETag` を付けるミドルウェアと、405 と `Allow` を返し、`OPTIONS` に答えるミドルウェア。
- サーバーなしでリクエストに答える `App::request`。テストにネットワークは必要ありません。

### リクエストとレスポンス

- ヘッダー、クエリ文字列、URL エンコードのフォーム、Cookie、HTTP の日時、条件付きリクエスト。
- 自分の型や任意の値を使う JSON のリクエストとレスポンス、`?pretty` で JSON を整形するミドルウェア。Rust 版は独自の実装を持ち、Blood 版では `std.json` を使います。

### サーバー

- HTTP/1.1 サーバー。keep-alive、パイプライン、chunked のリクエスト本文、時間の制限、本文の大きさの制限、`Date` ヘッダー、処理中のリクエストを終えてからの停止に対応しています。
- サーバーは、どちらの版でもすべてのコアを使います。
- Rust 版は、タスク、タイマー、TCP を備えた独自の非同期ランタイム `hokuchi-runtime` で動きます。Linux では epoll、macOS では kqueue を使います。

### 既知の制限

- サーバーは TLS と HTTP/2 に対応しておらず、接続数の制限もありません。インターネットに公開しないでください。
- Windows ではまだ動作しません。
- Rust 版のハンドラーの中では、`hokuchi-runtime` のタイマーとソケットをまだ await できません。
