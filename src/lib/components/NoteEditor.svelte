<script lang="ts">
  import { onDestroy, untrack } from "svelte";

  let {
    workId,
    note,
    onsave,
    onclose,
  }: {
    workId: string;
    note: string;
    /** 保存できたかどうかを返す */
    onsave: (workId: string, text: string) => Promise<boolean>;
    onclose: () => void;
  } = $props();

  const SAVE_DELAY_MS = 500;

  // 別の作品へ移動した瞬間の保存でも、書いていた作品に保存する
  const id = untrack(() => workId);
  let draft = $state("");
  let dirty = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let queue = Promise.resolve();

  // 一覧の再読み込みで、入力中の文章を上書きしない
  $effect(() => {
    const saved = note;
    if (!dirty && saved !== untrack(() => draft)) draft = saved;
  });

  function oninput() {
    dirty = true;
    clearTimeout(timer);
    timer = setTimeout(save, SAVE_DELAY_MS);
  }

  function save() {
    clearTimeout(timer);
    if (!dirty) return;
    const text = draft;
    // 古い内容が後から書き込まれないように、順番に保存する
    queue = queue.then(async () => {
      if ((await onsave(id, text)) && text === draft) dirty = false;
    });
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key !== "Escape" || event.isComposing) return;
    // 拡大表示まで閉じないようにする
    event.preventDefault();
    onclose();
  }

  onDestroy(save);
</script>

<textarea aria-label="メモ" placeholder="メモを書く" bind:value={draft} {oninput} {onkeydown} onblur={save}></textarea>

<style lang="scss">
  textarea {
    flex: 1;
    min-height: 0;
    resize: none;
  }
</style>
