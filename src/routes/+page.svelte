<header class="toolbar">
  <h1>ライブラリ</h1>
</header>

<main class="empty">
  <p>まだ画像がありません</p>
</main>

<style lang="scss">
  @use "$lib/styles/variables" as *;
  @use "$lib/styles/mixins" as *;

  .toolbar {
    padding: $space-md $space-lg;
    background: var(--color-surface);
    border-bottom: 1px solid var(--color-border);

    @include mobile {
      padding: $space-sm $space-md;
    }

    h1 {
      margin: 0;
      font-size: 1.125rem;
    }
  }

  .empty {
    padding: $space-lg;
    color: var(--color-text-muted);
    text-align: center;
  }
</style>
