# hokuchi へのコントリビューション

[English](CONTRIBUTING.md)

Issue と Pull Request は英語でも日本語でも書けます。すべてのコントリビューションに[行動規範](CODE_OF_CONDUCT.ja.md)が適用されます。脆弱性は Issue に書かず、[SECURITY.ja.md](SECURITY.ja.md) の手順で報告してください。

## 開発環境を用意する

[mise](https://mise.jdx.dev) をインストールし、リポジトリで次のコマンドを実行します。

```sh
mise bootstrap
```

このコマンドは次の手順を実行します。何度実行してもかまいません。

1. Linux では、`clang` パッケージがなければ、ディストリビューションのものをインストールします。Blood には Clang 16 以降が必要です。ディストリビューションの Clang がそれより古い場合は、新しいものを自分でインストールしてください。macOS では、Clang は Xcode Command Line Tools に含まれています。Windows では、Clang を自分でインストールしてください。
2. ほかのツールを、`mise.lock` に記録されたバージョンでインストールします。
3. `hk.pkl` で定義した Git hooks をインストールします。

mise のグローバル設定に `[bootstrap]` がある場合は、その内容も適用されます。`mise bootstrap --dry-run` で、変更内容を事前に確認できます。

Git hooks は次のとおりです。

| Hook | 内容 |
| --- | --- |
| `pre-commit` | ステージしたファイルを整形し、linter を実行する |
| `commit-msg` | メッセージが [Conventional Commits](https://www.conventionalcommits.org) に従っているか検査する |
| `post-commit` | [roborev](https://roborev.io) によるコミットのレビューをバックグラウンドで始める |
| `pre-push` | `test:rust` と `test:blood` を実行する。mutation test の対象は `main` と差がある行だけ |

### コミットのレビューを読む

roborev は、コミットごとに Claude Haiku でレビューします。手元のマシンの [Claude Code](https://code.claude.com/docs) をあなたのアカウントで動かすため、先に `claude` をインストールしてログインしてください。`claude` がなくてもコミットはできますが、レビューは失敗します。

| コマンド | 内容 |
| --- | --- |
| `mise exec -- roborev job wait` | 最後のコミットのレビューを待って表示する |
| `mise exec -- roborev job list --open` | まだ閉じていないレビューを一覧にする |
| `mise exec -- roborev tui` | すべてのレビューをターミナルで開く |
| `mise exec -- roborev job close ID` | 指摘を修正したか、対応しないと決めたレビューを閉じる |

モデルは `.roborev.toml` で、レビューの基準は `REVIEW.md` で決めています。roborev は `main` の `REVIEW.md` を読むため、変更はマージ後に反映されます。`post-commit` が追加される前に hooks をインストールした場合は、`mise bootstrap` をもう一度実行してください。

## 検査を実行する

`mise run check` は CI と同じ検査をすべて実行します。個別に実行することもできます。

| タスク | 検査の内容 |
| --- | --- |
| `mise run lint:workflows` | arbitre による GitHub Actions ワークフローの検査 |
| `mise run lint:actions-lock` | `.github/workflows/actions.lock` とワークフローおよび GitHub との一致 |
| `mise run lint:skills` | エージェント用スキル、その symlink、`skills-lock.json` の一致 |
| `mise run lint:tasks` | ファイルに書かれた mise のタスクがすべて存在することと、`mise bootstrap --dry-run` が動くこと |
| `mise run lint:editions` | 両版の公開名の一致と、同じテストケースを使っていること |
| `mise run lint:doc-examples` | ドキュメントのコード例がコンパイルでき、英語版と日本語版で同じであること |
| `mise run lint:links` | Markdown ファイル間のリンク先のファイルと見出しが存在すること。サイトのリンクは `docs:build` が検査します |
| `mise run lint:conflicts` | 解決していないマージの競合の印が残っていないこと |
| `mise run lint:release` | 両版のバージョンが同じであることと、日英の変更履歴にあるバージョンと日付が一致すること |
| `mise run lint:rust` | Clippy、依存がないこと、`unsafe` を使えるのが `hokuchi-runtime` だけであることの確認 |
| `mise run lint:blood` | `blood check` と `blood lint` |
| `mise run format:rust` | rustfmt |
| `mise run format:blood` | Blood のファイルとテストケースの行末の空白と末尾の改行（Blood にはまだ formatter がないため） |
| `mise run test:rust` | cargo-nextest によるテスト、95% 以上のカバレッジ、doctest、リリースビルドでの再テスト、mutation test |
| `mise run test:blood` | ネイティブエンジンでの Blood のテストと mutation test |
| `mise run test:examples` | `examples/` のアプリのビルドと、`cases.tsv` に対する両版の答え。ポート 3000 を使う |
| `mise run test:fuzz` | ランダムなリクエスト、URL、ルート、ヘッダー、JSON、フォームに対する両版の答えの一致 |
| `mise run docs:build` | ドキュメントサイトのリンク検査とビルド |

`lint:actions-lock` は GitHub API を呼び出すため、先に `gh auth login` でログインしてください。ワークフローの `uses:` 行を変更したら、`gh-actions-lock` を実行して lockfile をコミットします。各アクションのコミットは lockfile が固定するので、ワークフローには完全なバージョンタグを書きます。

`mise run bench` は 2 つの版の速度を比較します。結果がマシンに左右されるため、`mise run check` には含めていません。`mise run bench 5 cookie` とすると、名前に `cookie` を含むベンチマークだけを 5 回測ります。`BENCH_BASE=origin/main mise run bench` は、代わりに各版を `main` と比較し、変更で遅くなった処理を見つけます。プログラムの配置が変わるだけでも結果は 10% ほど動くため、小さな差は、名前で絞った実行でも確かめてください。

`mise run bench:load` は、両方の版のサーバーを起動し、64 本の接続からリクエストを送ります。1 秒あたりのリクエスト数と、応答までの時間を表示します。Linux ではサーバーとクライアントに別々の CPU を割り当てるので、先にほかのプログラムを終了してください。`mise run bench:load 3 10` とすると、サーバーごとに 10 秒の測定を 3 回行います。

`test:rust` と `test:blood` は、JUnit 形式のレポートも `target/` に書き出します。CI はこれを [Trunk Flaky Tests](https://docs.trunk.io/flaky-tests/overview) に送り、同じコードで成功したり失敗したりするテストを見つけます。

`mise run macos:rust` は、デバッグビルドとリリースビルドでの Rust のテストと、macOS だけでコンパイルされるコードの mutation test を macOS で実行します。CI でも、`main` への push のたびと、Rust のコード、そのテストケース、使用するツールのどれかを変更するプルリクエストで、macOS で実行します。空いている macOS のマシンが 15 分間見つからないと、GitHub がジョブを取り消します。そのときは、ジョブを再実行してください。

`mise run plan:check` は、マイルストーンの issue どうしに矛盾がないかを確認します。手元の変更ではなく GitHub の内容を調べるため、`mise run check` には含めていません。

[Trunk Dynamic CI](https://docs.trunk.io/dynamic-ci) は、Pull Request に必要のない検査を省くことがあります。マージキューでは、すべての検査を実行します。省いた検査は結果を報告しないため、`main` の ruleset では `check-pass` を必須にしています。`check-pass` は、`check` ジョブのすべてのタスクが成功したか、Trunk が省いた場合だけ合格します。そのため、`check` の matrix に追加したタスクは、ruleset を変更しなくても必須になります。

`main` の ruleset で新しい検査を必須にしたら、開いているすべての Pull Request のブランチを **Update branch** ボタンで更新してください。その検査より古いブランチでは検査が一度も実行されないため、表示される検査がすべて成功していても、Pull Request はマージできないままになります。これを避けるために `renovate.json` の `rebaseWhen` を `behind-base-branch` にしないでください。マージキューに入っている Pull Request は、リベースされると[検査の完了待ちに戻ります](https://docs.trunk.io/merge-queue/concepts-and-optimizations/common-problems)。

ドキュメントサイトをプレビューするには、`mise run docs:dev` を実行します。

### ランダムなテストを実行する

`mise run test:fuzz` は、共有のケースをランダムに変えます。Rust 版が `cases/` のコピーに答えを書き、Blood のテストがそのコピーを読みます。失敗すると、入力とシードを表示します。違いを修正する前に、その入力を `cases/` に追加してください。

CI は、どの pull request でも同じシードを使います。`.github/workflows/fuzz.yml` のワークフローは毎晩、新しいシードで 20 回実行します。失敗すると issue「Random tests fail」を作り、すでに開いていればコメントします。`FUZZ_SEED=2 mise run test:fuzz` とすると別のシードを使い、`mise run test:fuzz 20` とすると 20 回実行します。

新しいパーサーなど、クライアントからの入力を読むコードには、このテストが必要です。

1. ケースを `cases/` のファイルに書き、両版のテストから読みます。
2. Rust のテストファイルに、名前が `write_random_` で始まる ignored なテストを追加します。`random_inputs` で入力を作り、ケースのファイルの形式で答えと一緒に書き出します。短い例は `tests/fields.rs` です。

新しいテストと、そのファイルを読む Blood のテストは、`test:fuzz` が自動で見つけます。

### カバレッジと mutation test の条件を満たす

カバレッジは、テストが実行したコードの割合です。mutation test は、関数の戻り値などのコードを 1 か所ずつ書き換え（変異）、テストが失敗することを確かめます。

- [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) は、Rust のテストが行またはリージョンの 95% 以上を実行しないと失敗します。doctest は数えません。Blood にはまだカバレッジの検査がありません。
- Rust の [cargo-mutants](https://mutants.rs) と Blood の [Pathogen](https://github.com/drj613/pathogen) は、テストが変異を 1 つでも見逃すと失敗します。Pathogen は、初回の実行時に `scripts/pathogen.sh` がビルドします。

プルリクエストでは、変更した行だけに mutation test を実行します。変更していない行の変異が見逃されるようになることもあるため、`main` への push ごとにすべてのコードで実行します。`main` で検査が失敗すると、CI が「CI fails on main」という Issue を作成します。Issue がまだ開いている場合は、そこにコメントします。新しいプルリクエストで修正し、Issue を閉じてください。

作業中は、`mise run mutants:changed` を使うと、`main` と差がある行の mutation test だけを実行できます。

変異が見逃されたら、それを検出するテストを追加します。変異後の動作が元のコードと完全に同じ場合は、どのテストでも検出できません。その場合は、理由を付けて除外します。

- Rust では、`.cargo/mutants.toml` の `exclude_re` にパターンを追加し、理由をコメントに書きます。
- Blood では、`sh scripts/pathogen.sh FILE.blood:LINE --accept "理由"` を実行し、`pathogen-accepted.json` をコミットします。

処理を省くだけの条件は、結果が変わらないため見逃されがちです。Blood では、余分な処理がメモリを確保する場合に限り、`@budget(max_heap_allocs: N)` を付けたテスト用の関数で検出できます。短い文字列はメモリを確保しないので、30 文字を超える文字列を使ってください。

## コードを変更する

1. 機能の追加や API の変更をする場合は、先に Issue を作成します。
2. `src/` に Rust で変更を書きます。OS を呼び出すコードは `crates/hokuchi-runtime/` に書きます。テストケースは `cases/` に置き、`tests/` のテストから読み込みます。
3. `blood/` に Blood で移植し、同じテストケースを読み込みます。
4. Blood 版からより良い設計が見つかったら、Rust に戻します。
5. 新しい部分を追加した場合は、README の状態の表を更新します。

1 つの Pull Request を手順 2 で終えてもかまいません。その場合は、残りの手順を Pull Request に書いてください。

すべての変更に次の 3 つの規則が適用されます。

- どちらの版にも依存を追加しないでください。Rust の `dev-dependencies` を追加する場合は、理由を Pull Request に書いてください。
- 変更によって速くなったと主張する場合は、ベンチマークとその結果を含めてください。
- 英語版と日本語版のドキュメントは同時に更新してください。英語版が原文です。

## バージョンをリリースする

タグを付けると、[GitHub Release](https://github.com/hatai/hokuchi/releases) が作られます。crates.io への公開は、手順 4 で手動で行います。

1. リリースを準備する Pull Request を作成します。
   - `Cargo.toml`、`crates/hokuchi-runtime/Cargo.toml`、`blood/package.blood` のバージョンを変更します。`Cargo.toml` には、`[dependencies]` に `hokuchi-runtime` のバージョンもあります。`cargo update --workspace` を実行して `Cargo.lock` を更新します。
   - `CHANGELOG.md` と `CHANGELOG.ja.md` で、そのバージョンの見出しの「未リリース」を日付に置き換えます。日本語版は `## 0.1.0（2027-01-31）` のように書きます。
   - `mise run release:notes v0.1.0` を実行します。バージョンと変更履歴を検査し、リリースの本文を `target/release-notes.md` に書き出します。
2. マージされたら、`main` のコミットにタグを付けて push します。

   ```sh
   git fetch origin main &&
   git tag v0.1.0 origin/main &&
   git checkout v0.1.0 &&
   git push origin v0.1.0
   ```

   push の前に、タグをチェックアウトしてください。`pre-push` フックがテストするのは、push するコミットではなく、手元のファイルです。

3. `.github/workflows/release.yml` のワークフローが同じ検査をもう一度行い、タグが `main` にない場合も停止します。その後、[create-gh-release-action](https://github.com/taiki-e/create-gh-release-action) が、日英の変更履歴を本文にしたリリースを公開します。`0.2.0-beta.1` のようなバージョンは、プレリリースになります。

4. タグのコミットから、2 つの crate を crates.io に公開します。[crates.io](https://crates.io/settings/tokens) で、有効期限の短い API トークンを作成してください。スコープは `publish-update` で、新しい crate には `publish-new` も必要です。公開したバージョンは、あとから差し替えられません。

   ```sh
   git checkout v0.1.0 &&
   cargo login &&
   cargo publish --workspace --locked
   cargo logout
   ```

   `hokuchi-runtime` だけが公開された場合は、`cargo publish -p hokuchi --locked` で残りを公開します。

5. 空のフォルダーで、公開したバージョンを使って導入ガイドのとおりに試します。その後、`docs/content/getting-started.mdx` と `docs/content/ja/getting-started.mdx` の `blood pkg add` コマンドのバージョンを変更する Pull Request を作成します。`cargo add` は変更不要です。プレリリースでは、この手順は要りません。

リリースが作られる前にワークフローが失敗した場合は、GitHub のタグを `git push origin --delete v0.1.0` で、手元のタグを `git tag -d v0.1.0` で削除します。その後、Pull Request で問題を修正してから、新しいコミットにタグを付けてください。
