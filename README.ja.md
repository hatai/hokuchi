# hokuchi

[English](README.md) | [ドキュメント](https://hatai.github.io/hokuchi/ja)

hokuchi（火口）は、Rust と [Blood](https://github.com/anomalyco/blood) の両方で書かれた、依存ゼロの Web フレームワークです。API は [Hono](https://hono.dev) を手本にしています。

> [!WARNING]
> hokuchi は開発を始めたばかりです。サーバーはまだ TLS に対応していないため、インターネットに公開しないでください。

## 現在の状態

| 部分 | Rust | Blood |
| --- | --- | --- |
| HTTP メソッド | 動作する | 動作する |
| ヘッダー | 動作する | 動作する |
| リクエストとレスポンス | 動作する | 動作する |
| クエリ文字列と URL エンコードのフォーム | 動作する | 動作する |
| HTTP の日時 | 動作する | 動作する |
| `ETag` と条件付きリクエスト | 動作する | 動作する |
| クライアントが望む形式、言語、圧縮方式の選択 | 動作する | 動作する |
| gzip でのデータの圧縮 | 動作する | `std.compress` |
| パス、クエリ、Cookie、ヘッダーからの言語の判定 | 動作する | 動作する |
| Cookie（署名付きも可） | 動作する | 動作する |
| Base64（標準と URL 用の文字） | 動作する | `std.enc` |
| ハッシュ（SHA-1、SHA-256、SHA-384、SHA-512） | 動作する | `std.crypto` |
| HMAC（SHA-256、SHA-384、SHA-512）と秘密の値の比較 | 動作する | `std.crypto` |
| トークンやセッション ID のための、ハンドラーでのランダムなバイト列 | 動作する | 動作する |
| ルーター | 動作する | 動作する |
| アプリとハンドラー（サーバーなし） | 動作する | 動作する |
| ミドルウェアとエラー処理 | 動作する | 動作する |
| ステータス付きのエラーと、`application/problem+json` 形式の応答 | 動作する | 動作する |
| パス、クエリ、ヘッダー、URL エンコードのフォーム、JSON の型付きの入力と、誤った値をすべて伝える応答 | 動作する | 動作する |
| ハンドラーで共有する状態と、リクエストごとの値 | 動作する | 動作する |
| ログ、リクエスト ID、`Server-Timing`、CORS、本文の上限、末尾のスラッシュのミドルウェア | 動作する | 動作する |
| レベルとフィールドを持つログ（テキストか JSON） | 動作する | 動作する |
| パスの下へのアプリのマウント | 動作する | 動作する |
| 405 と `Allow` を返し、`OPTIONS` に応答するミドルウェア | 動作する | 動作する |
| `some`、`every`、`except` によるミドルウェアの組み合わせ | 動作する | 動作する |
| セキュリティ関連のヘッダーと CSRF 対策のミドルウェア | 動作する | 動作する |
| Basic 認証と Bearer 認証のミドルウェア | 動作する | 動作する |
| アプリのオプション（ベースパス、末尾の `/` の無視） | 動作する | 動作する |
| フォームからの `PUT`、`PATCH`、`DELETE` の送信 | 動作する | 動作する |
| ハンドラーの時間の制限 | 動作する | ハンドラーは待てない |
| ホスト名ごとのルートと、許可するホスト名の指定 | 動作する | 動作する |
| HTTP/1.1 のパーサーとシリアライザー（通信なし） | 動作する | 動作する |
| WebSocket のハンドシェイクとメッセージ（通信なし）。サーバーはまだ WebSocket を開けない | 動作する | 動作する |
| HTTP/1.1 サーバー | 動作する | 動作する |
| ハンドラーが少しずつ送るレスポンスの本文 | 動作する | 動作する |
| Server-Sent Events と、何も送らない接続を保つコメント | 動作する | 動作する |
| ハンドラーが少しずつ読むリクエストの本文と `Expect: 100-continue` | 動作する | 動作する |
| ファイル付きのフォーム（`multipart/form-data`）を少しずつ読む機能 | 動作する | 動作する |
| サーバーの設定（制限時間、大きさの上限、接続数の上限） | 動作する | 動作する |
| クライアントのアドレス | 動作する | `hokuchi_remote` |
| 信頼するプロキシのヘッダー（`Forwarded`、`X-Forwarded-For`）から調べるクライアントのアドレス | 動作する | `hokuchi_remote` |
| フォルダーのファイルの送信（`ETag`、`Last-Modified`、`Range` に対応） | 動作する | `hokuchi_files` |
| `index.html`、シングルページアプリ、`Cache-Control`、ダウンロード | 動作する | `hokuchi_files` |
| Unix ソケットで待ち受けるサーバー | 動作する | `hokuchi_unix` |
| Linux と macOS に加えて Windows で動くサーバー | 動作する | 動作する（Blood の Windows 対応は実験的） |
| 送信側が複数、受信側が 1 つの、容量に上限があるチャネル | 動作する | `std.sync`。ハンドラーでは使えない |
| 送信側も受信側も複数のブロードキャスト | 動作する | 動作する。メッセージを待つことはできない |
| SIGTERM と Ctrl+C を受けると、処理中のリクエストを終えてから停止 | 動作する | `hokuchi_signals` |
| JSON の値と、自分の型での JSON の読み書き | 動作する | `std.json` |
| JSON のリクエストとレスポンス、字下げ付きの出力 | 動作する | 動作する |

v1.0 までの計画は[マイルストーン](https://github.com/hatai/hokuchi/milestones)にあります。

## 設計

- **依存ゼロ。** Rust 版は Rust の標準ライブラリだけを、Blood 版は `std` だけを使います。どちらかに依存が増えると CI が失敗します。
- **独自の非同期ランタイム。** [Tokio](https://tokio.rs) はランタイム設計の参考資料であり、依存ではありません。
- **2 つの版。** Rust のクレートと Blood のパッケージは同じ機能を提供します。どちらか一方だけでも使えます。

## 開発の進め方

どの機能も次の 3 段階で作ります。

1. Rust で書く。
2. Blood で書き直し、実行速度を最適化する。
3. Blood 版で得た改善を Rust に戻す。

Blood のコードは削除せず、Blood 版として残します。各段階の詳細は[開発フロー](https://hatai.github.io/hokuchi/ja/development-flow)を参照してください。

## リポジトリの構成

| パス | 内容 |
| --- | --- |
| `src/` | Rust のクレート |
| `crates/hokuchi-runtime/` | Rust 版の非同期ランタイム。`unsafe` を使う唯一のクレート |
| `blood/` | Blood のパッケージ |
| `blood-*/` | ファイルやシグナルなど、別の権限が必要な機能のための Blood のパッケージ |
| `examples/` | 動くアプリの例。どれも Rust 版と Blood 版がある |
| `integrations/` | データベースのクライアント、ログのライブラリ、serde など、ほかのライブラリと hokuchi を組み合わせるプログラム。公開する crate には含まれない |
| `docs/` | [Blume](https://useblume.dev) で作るドキュメントサイト |

## 開発に参加する

[mise](https://mise.jdx.dev) をインストールし、次のコマンドを実行します。Blood には Clang 16 以降も必要です。`mise bootstrap` が Clang をインストールするのは Linux だけです。

```sh
mise bootstrap    # ツールと Git hooks をインストールする。Linux では Clang も入れる
mise run check    # CI と同じ検査をすべて実行する
```

詳細は [CONTRIBUTING.ja.md](CONTRIBUTING.ja.md) を参照してください。

## ライセンス

[MIT](LICENSE)
