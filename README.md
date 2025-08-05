# rustc-ja

このプロジェクトは、 Rust のコンパイルエラーメッセージを日本語化することを目的としています。  
`rustc wrapper` として動作します。

Rust 初心者なりに AI を活用しながら作ったので、もしかしたらコードの品質が微妙かもしれません。あしからず。

## How to use

1. リポジトリをクローンします。
   ```bash
   git clone https://github.com/ShieruCHR/rustc-ja.git
   ```
2. ビルドします。（それほど時間はかからないはずです）
   ```bash
   cargo build --release
   ```
3. `rustc-ja`を使用したいプロジェクトで、`RUSTC_WRAPPER` 環境変数を設定するか、`.cargo/config.toml` に以下のように設定します。（パスはビルドした `rustc-ja` のパスに置き換えてください）
   ```toml
   [build]
   rustc-wrapper = "path/to/bin/rustc-ja"
   ```
4. エラーの含まれるプロジェクトをビルドし、コンパイルエラーが日本語で表示されることを確認します。

`cargo check` の結果は、日本語化されたテキストを `annotate-snippets` クレートで表示しています。純粋な`cargo check`の結果と比べると、差異が目立つかもしれません。  
`rust-analyzer` の結果は比較的正しく日本語訳されているはずです。

## Translation

翻訳ファイルは、ユーザースペースの `.config/rustc-ja/rules.toml` に保存されます。  
存在しない場合、自動的に生成されます。

エラーハンドリングが雑なので、不正な形式の正規表現や構文エラーがあるともしかしたらパニックします。すんません。

なお、バイナリを更新しても翻訳ファイルは更新されません。  
リポジトリから最新の翻訳ファイルを取得して更新するか、翻訳ファイルを削除したうえでクローン・ビルドをすると更新できます。

## Need help?

翻訳ミス、不具合、改善点などあれば Issues で教えてください。
