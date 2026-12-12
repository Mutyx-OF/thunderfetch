<script lang="ts">
  import { icons } from "../lib/icons";

  let {
    name,
    size = 16,
    stroke = 1.7,
    class: klass = "",
  }: { name: string; size?: number; stroke?: number; class?: string } = $props();

  const paths = $derived(icons[name] ?? icons.file ?? []);
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width={stroke}
  stroke-linecap="round"
  stroke-linejoin="round"
  class={klass}
  aria-hidden="true"
>
  {#each paths as d}
    <path {d} />
  {/each}
</svg>
