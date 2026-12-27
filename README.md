# illustration_view

イラストを1か所にまとめて閲覧する個人用アプリ (Windows / macOS / Android)。
設計は [DESIGN.md](DESIGN.md) を参照。

## 開発

前提: Node.js、pnpm、Rust、[Tauriの必要パッケージ](https://v2.tauri.app/start/prerequisites/)

```sh
pnpm install
pnpm tauri dev   # アプリを起動
pnpm dev         # 画面だけをブラウザで確認
pnpm check       # 型チェック
cd src-tauri && cargo test   # Rust側のテスト
```

環境変数 `ILLUSTRATION_VIEW_DIR` にフォルダを指定すると、開発ビルドの保存先 (画像、DB、サムネイル) がそこに変わる。
