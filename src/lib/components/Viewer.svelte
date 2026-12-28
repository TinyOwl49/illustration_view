<script lang="ts">
  import { slide } from "svelte/transition";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import NoteEditor from "$lib/components/NoteEditor.svelte";
  import {
    addTag,
    fetchTitle,
    imageUrl,
    removeTag,
    renameWork,
    setNote,
    setSource,
    workTitle,
    type Work,
  } from "$lib/library";

  let {
    work,
    hasPrev,
    hasNext,
    allTags,
    onmove,
    onclose,
    onchange,
  }: {
    work: Work;
    hasPrev: boolean;
    hasNext: boolean;
    allTags: string[];
    onmove: (step: 1 | -1) => void;
    onclose: () => void;
    onchange: (workId?: string) => Promise<void>;
  } = $props();

  const MAX_ZOOM = 16;

  // 表示だけを変える。作品を移動しても維持し、拡大表示を閉じると元に戻る
  const LOOKS = [
    { name: "カラー", filter: undefined },
    { name: "モノクロ", filter: "grayscale(1)" },
    { name: "線画", filter: "url(#line-art)" },
  ];
  let look = $state.raw(LOOKS[0]);

  // 操作がないまま一定時間たったら、画像に重なるボタンを隠す
  const IDLE_MS = 2500;
  let idle = $state(false);
  let idleTimer: ReturnType<typeof setTimeout> | undefined;

  function wake() {
    idle = false;
    clearTimeout(idleTimer);
    idleTimer = setTimeout(() => (idle = true), IDLE_MS);
  }

  $effect(() => {
    wake();
    return () => clearTimeout(idleTimer);
  });

  let dialog: HTMLDialogElement;
  let stage: HTMLDivElement;
  let noteButton: HTMLButtonElement;
  let sourceButton: HTMLButtonElement;
  let sourcePopup: HTMLFormElement;
  let sourceInput: HTMLInputElement;
  let img = $state<HTMLImageElement>();

  let page = $state(0);
  let zoom = $state(1);
  let offset = $state({ x: 0, y: 0 });
  let dragging = $state(false);

  let title = $state("");
  let editingTitle = $state(false);
  // 作品を移動しても開いたままにする
  let noteOpen = $state(false);
  let newTag = $state("");
  let url = $state("");
  let saving = $state(false);
  let fetching = $state(false);
  let error = $state("");
  let sourceError = $state("");

  let image = $derived(work.images[Math.min(page, work.images.length - 1)]);
  let canPrev = $derived(page > 0 || hasPrev);
  let canNext = $derived(page < work.images.length - 1 || hasNext);

  $effect(() => dialog.showModal());

  let workId = $derived(work.id);
  $effect(() => {
    workId;
    page = 0;
    newTag = "";
    error = "";
    sourceError = "";
  });

  // 一覧の再読み込みだけでは、入力中のURLや拡大の状態を変えない
  let sourceUrl = $derived(work.source_url ?? "");
  $effect(() => {
    workId;
    url = sourceUrl;
  });

  let hash = $derived(image.hash);
  $effect(() => {
    hash;
    resetView();
  });

  function resetView() {
    zoom = 1;
    offset = { x: 0, y: 0 };
  }

  function move(step: 1 | -1) {
    const next = page + step;
    if (next >= 0 && next < work.images.length) page = next;
    else if (step === 1 ? hasNext : hasPrev) onmove(step);
  }

  function zoomAt(event: MouseEvent, target: number) {
    const next = Math.min(MAX_ZOOM, Math.max(1, target));
    if (next === 1) return resetView();
    const rect = stage.getBoundingClientRect();
    const x = event.clientX - rect.left - rect.width / 2;
    const y = event.clientY - rect.top - rect.height / 2;
    const ratio = next / zoom;
    offset = { x: x - (x - offset.x) * ratio, y: y - (y - offset.y) * ratio };
    zoom = next;
  }

  function onwheel(event: WheelEvent) {
    event.preventDefault();
    zoomAt(event, zoom * Math.exp(-event.deltaY * 0.002));
  }

  function toggleActualSize(event: MouseEvent) {
    if (zoom !== 1 || !img) return resetView();
    const actual = image.width / (img.clientWidth * devicePixelRatio);
    zoomAt(event, Math.max(actual, 2));
  }

  function onpointerdown(event: PointerEvent) {
    if (event.button !== 0 || zoom === 1) return;
    stage.setPointerCapture(event.pointerId);
    dragging = true;
  }

  function onpointermove(event: PointerEvent) {
    if (dragging) {
      offset = { x: offset.x + event.movementX, y: offset.y + event.movementY };
    }
  }

  function onkeydown(event: KeyboardEvent) {
    wake();
    if (event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement) return;
    if (event.key === "ArrowLeft") move(-1);
    else if (event.key === "ArrowRight") move(1);
    else return;
    event.preventDefault();
  }

  function editTitle() {
    if (fetching) return;
    title = work.title ?? "";
    editingTitle = true;
  }

  async function rename() {
    if (!editingTitle) return;
    editingTitle = false;
    const id = workId;
    if (title.trim() === (work.title ?? "")) return;
    error = "";
    try {
      await renameWork(id, title);
      await onchange();
    } catch (e) {
      if (id === workId) error = String(e);
    }
  }

  function onTitleKeydown(event: KeyboardEvent) {
    // 日本語変換の確定や取り消しのキーは無視する
    if (event.isComposing) return;
    if (event.key === "Enter") rename();
    else if (event.key === "Escape") editingTitle = false;
    else return;
    // Escapeで拡大表示まで閉じないようにする
    event.preventDefault();
  }

  async function changeTags(action: (workId: string) => Promise<void>) {
    const id = workId;
    error = "";
    try {
      await action(id);
      await onchange();
    } catch (e) {
      if (id === workId) error = String(e);
    }
  }

  function submitTag(event: SubmitEvent) {
    event.preventDefault();
    const name = newTag;
    if (!name.trim()) return;
    newTag = "";
    changeTags((id) => addTag(id, name));
  }

  function closeNote() {
    noteOpen = false;
    noteButton.focus();
  }

  async function saveNote(id: string, text: string) {
    error = "";
    try {
      await setNote(id, text);
      await onchange();
      return true;
    } catch (e) {
      // 別の作品へ移動した後でも、書いた内容が残っていないことを知らせる
      error = `メモを保存できませんでした: ${e}`;
      return false;
    }
  }

  function placeSourcePopup() {
    const rect = sourceButton.getBoundingClientRect();
    // 狭い画面でも左右にはみ出さないようにする
    const width = Math.min(420, innerWidth - 32);
    const right = Math.min(innerWidth - rect.right, innerWidth - 16 - width);
    sourcePopup.style.width = `${width}px`;
    sourcePopup.style.right = `${right}px`;
    sourcePopup.style.bottom = `${innerHeight - rect.top + 8}px`;
  }

  function onSourceToggle(event: ToggleEvent) {
    if (event.newState === "open") sourceInput.focus();
    // 保存しなかった入力は残さない
    else url = sourceUrl;
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    saving = true;
    sourceError = "";
    try {
      await onchange(await setSource(work.id, url));
    } catch (e) {
      sourceError = String(e);
      return;
    } finally {
      saving = false;
    }
    if (sourceUrl) await loadTitle();
  }

  async function loadTitle() {
    const id = workId;
    fetching = true;
    sourceError = "";
    try {
      await fetchTitle(id);
      await onchange();
    } catch (e) {
      // 取得中に別の作品へ移動していたら表示しない
      if (id === workId) sourceError = String(e);
    } finally {
      fetching = false;
    }
  }
</script>

<!-- 押したボタンが無効になるとフォーカスがdialogの外に移るため、windowで受け取る -->
<svelte:window
  {onkeydown}
  onpointermove={wake}
  onpointerdown={wake}
  onwheel={wake}
  onresize={placeSourcePopup}
/>

<dialog bind:this={dialog} {onclose} aria-label={workTitle(work)}>
  <div class="body">
    <div class="view">
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class={["stage", { zoomed: zoom > 1, dragging }]}
        bind:this={stage}
        {onwheel}
        {onpointerdown}
        {onpointermove}
        onpointerup={() => (dragging = false)}
        onpointercancel={() => (dragging = false)}
        ondblclick={toggleActualSize}
      >
        {#key image.hash}
          <img
            bind:this={img}
            src={imageUrl(image.hash)}
            width={image.width}
            height={image.height}
            alt={workTitle(work)}
            draggable="false"
            style:filter={look.filter}
            style:transform="translate({offset.x}px, {offset.y}px) scale({zoom})"
          />
        {/key}
      </div>

      <button type="button" class={["nav prev", { idle }]} disabled={!canPrev} onclick={() => move(-1)} aria-label="前へ">‹</button>
      <button type="button" class={["nav next", { idle }]} disabled={!canNext} onclick={() => move(1)} aria-label="次へ">›</button>
    </div>

    {#if noteOpen}
      <aside
        id="note"
        aria-label="メモ"
        transition:slide={{ axis: "x", duration: 150 }}
        {@attach (aside) => aside.querySelector("textarea")?.focus({ preventScroll: true })}
      >
        <div class="note">
          <header>
            <strong>メモ</strong>
            <button type="button" aria-label="メモを閉じる" onclick={closeNote}>×</button>
          </header>
          {#key workId}
            <NoteEditor {workId} note={work.note ?? ""} onsave={saveNote} onclose={closeNote} />
          {/key}
        </div>
      </aside>
    {/if}
  </div>

  <!-- ぼかした反転画像を覆い焼きで重ねると、平らな部分が白く飛んで輪郭だけが残る -->
  <svg class="filters" aria-hidden="true">
    <filter id="line-art" x="0" y="0" width="100%" height="100%" color-interpolation-filters="sRGB">
      <feFlood flood-color="#fff" />
      <feComposite in="SourceGraphic" operator="over" />
      <feColorMatrix type="saturate" values="0" result="gray" />
      <feComponentTransfer>
        <feFuncR type="table" tableValues="1 0" />
        <feFuncG type="table" tableValues="1 0" />
        <feFuncB type="table" tableValues="1 0" />
      </feComponentTransfer>
      <feGaussianBlur stdDeviation="2" edgeMode="duplicate" />
      <feBlend in2="gray" mode="color-dodge" />
      <feComponentTransfer>
        <feFuncR type="gamma" exponent="3" />
        <feFuncG type="gamma" exponent="3" />
        <feFuncB type="gamma" exponent="3" />
      </feComponentTransfer>
    </filter>
  </svg>

  <footer>
    <div class="info">
      {#if editingTitle}
        <input
          type="text"
          aria-label="タイトル"
          placeholder={workTitle({ ...work, title: null })}
          bind:value={title}
          onblur={rename}
          onkeydown={onTitleKeydown}
          {@attach (input) => {
            input.focus();
            input.select();
          }}
        />
      {:else}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <strong title="ダブルクリックで編集" ondblclick={editTitle}>{workTitle(work)}</strong>
      {/if}
      <span>
        {#if work.images.length > 1}{page + 1} / {work.images.length}・{/if}{image.width}×{image.height}・{new Date(
          work.added_at,
        ).toLocaleDateString("ja-JP")}に追加
      </span>
    </div>
    <div class="tags">
      {#each work.tags as tag (tag)}
        <span class="tag">
          {tag}
          <button type="button" aria-label="タグ「{tag}」を外す" onclick={() => changeTags((id) => removeTag(id, tag))}>
            ×
          </button>
        </span>
      {/each}
      <form onsubmit={submitTag}>
        <input type="text" list="all-tags" placeholder="タグを追加" aria-label="タグを追加" bind:value={newTag} />
      </form>
      <datalist id="all-tags">
        {#each allTags.filter((tag) => !work.tags.includes(tag)) as tag (tag)}
          <option value={tag}></option>
        {/each}
      </datalist>
    </div>
    <select aria-label="表示" bind:value={look}>
      {#each LOOKS as item (item.name)}
        <option value={item}>{item.name}</option>
      {/each}
    </select>
    <button
      type="button"
      class={["link", { unset: !sourceUrl }]}
      bind:this={sourceButton}
      popovertarget="source"
      aria-label="出典"
      title={sourceUrl || "出典を登録"}
    >
      <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
        <path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71" />
        <path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71" />
      </svg>
    </button>
    <form
      id="source"
      class="source"
      popover="auto"
      aria-label="出典"
      bind:this={sourcePopup}
      onbeforetoggle={placeSourcePopup}
      ontoggle={onSourceToggle}
      onsubmit={save}
    >
      <input
        type="text"
        inputmode="url"
        placeholder="出典のURL"
        aria-label="出典のURL"
        bind:this={sourceInput}
        bind:value={url}
      />
      <div class="actions">
        <button type="button" disabled={saving || fetching || !sourceUrl} onclick={loadTitle}>
          {fetching ? "取得中…" : "タイトルを取得"}
        </button>
        <button
          type="button"
          disabled={!sourceUrl}
          onclick={() => openUrl(sourceUrl).catch((e) => (sourceError = String(e)))}
        >
          開く
        </button>
        <button type="submit" disabled={saving || fetching || url.trim() === sourceUrl}>保存</button>
      </div>
      {#if sourceError}<p role="alert">{sourceError}</p>{/if}
    </form>
    <button
      type="button"
      class={{ unset: !work.note }}
      bind:this={noteButton}
      aria-expanded={noteOpen}
      aria-controls="note"
      onclick={() => (noteOpen = !noteOpen)}
    >
      メモ
    </button>
    <button type="button" onclick={() => dialog.close()}>閉じる</button>
    {#if error}<p role="alert">{error}</p>{/if}
  </footer>
</dialog>

<style lang="scss">
  @use "$lib/styles/variables" as *;
  @use "$lib/styles/mixins" as *;

  dialog {
    width: 100vw;
    max-width: none;
    height: 100vh;
    max-height: none;
    padding: 0;
    color: var(--color-text);
    background: var(--color-bg);
    border: 0;

    &[open] {
      display: flex;
      flex-direction: column;
    }
  }

  .body {
    position: relative;
    display: flex;
    flex: 1;
    min-height: 0;
  }

  .view {
    position: relative;
    display: flex;
    flex: 1;
    min-width: 0;
  }

  aside {
    flex: none;
    width: 320px;
    background: var(--color-surface);
    border-left: 1px solid var(--color-border);

    @include mobile {
      position: absolute;
      inset: 0 0 0 auto;
      max-width: 85%;
    }
  }

  .note {
    display: flex;
    flex-direction: column;
    gap: $space-sm;
    height: 100%;
    padding: $space-md;

    header {
      display: flex;
      align-items: center;
      justify-content: space-between;
    }
  }

  .stage {
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: center;
    min-width: 0;
    overflow: hidden;
    touch-action: none;
    user-select: none;

    &.zoomed {
      cursor: grab;
    }

    &.dragging {
      cursor: grabbing;
    }
  }

  img {
    width: auto;
    height: auto;
    max-height: 100%;
  }

  .nav {
    position: absolute;
    top: 50%;
    width: 44px;
    height: 64px;
    padding: 0;
    font-size: 2rem;
    line-height: 1;
    transform: translateY(-50%);
    transition: opacity 0.15s;

    &.idle {
      opacity: 0;
      transition-duration: 0.6s;
    }

    &:disabled {
      visibility: hidden;
    }
  }

  .prev {
    left: $space-sm;
  }

  .next {
    right: $space-sm;
  }

  // display: none にするとフィルターが効かなくなる
  .filters {
    position: absolute;
    width: 0;
    height: 0;
  }

  footer {
    display: flex;
    flex-wrap: wrap;
    gap: $space-sm $space-md;
    align-items: center;
    padding: $space-sm $space-md;
    background: var(--color-surface);
    border-top: 1px solid var(--color-border);
  }

  .info {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 200px;

    strong {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    input {
      flex: none;
      font-weight: bold;
    }

    span {
      color: var(--color-text-muted);
      font-size: 0.8125rem;
    }
  }

  .link {
    display: grid;
    place-items: center;
    padding: 5px $space-sm;
  }

  .unset {
    color: var(--color-text-muted);
  }

  svg {
    fill: none;
    stroke: currentcolor;
    stroke-linecap: round;
    stroke-linejoin: round;
    stroke-width: 2;
  }

  .source {
    inset: auto;
    margin: 0;
    padding: $space-md;
    color: var(--color-text);
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: $radius;
    box-shadow: 0 4px 16px rgb(0 0 0 / 25%);

    &:popover-open {
      display: grid;
      gap: $space-sm;
    }

    p {
      overflow-wrap: anywhere;
    }
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: $space-sm;
    justify-content: flex-end;
  }

  .tags {
    display: flex;
    flex: 1;
    flex-wrap: wrap;
    gap: $space-xs $space-sm;
    align-items: center;
    min-width: 280px;
    max-height: 20vh;
    overflow-y: auto;
    font-size: 0.875rem;

    input {
      width: 160px;
    }
  }

  .tag {
    display: inline-flex;
    align-items: center;
    padding-left: $space-sm;
    overflow-wrap: anywhere;
    background: var(--color-bg);
    border: 1px solid var(--color-border);
    border-radius: $radius;

    button {
      padding: 2px $space-sm;
      color: var(--color-text-muted);
      background: none;
      border: 0;

      &:hover {
        color: var(--color-text);
      }
    }
  }

  p {
    flex-basis: 100%;
    margin: 0;
    color: var(--color-danger);
  }
</style>
