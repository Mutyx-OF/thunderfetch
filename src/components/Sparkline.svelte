<script lang="ts">
  /** 60-sample glowing area chart. Values are bytes per second. */
  let { history, height = 62 }: { history: number[]; height?: number } = $props();

  const W = 440;
  const id = `spark-${Math.random().toString(36).slice(2, 8)}`;

  const geometry = $derived.by(() => {
    const data = history.length > 1 ? history : [0, 0];
    const max = Math.max(...data, 1) * 1.12;
    const n = data.length;
    const pts = data.map((v, i) => ({
      x: (i / (n - 1)) * W,
      y: height - Math.max(0, Math.min(1, v / max)) * (height - 4) - 2,
    }));

    // Catmull-Rom to cubic bezier for a smooth line.
    let line = `M ${pts[0].x.toFixed(2)} ${pts[0].y.toFixed(2)}`;
    for (let i = 0; i < pts.length - 1; i += 1) {
      const p0 = pts[i - 1] ?? pts[i];
      const p1 = pts[i];
      const p2 = pts[i + 1];
      const p3 = pts[i + 2] ?? p2;
      const c1x = p1.x + (p2.x - p0.x) / 6;
      const c1y = p1.y + (p2.y - p0.y) / 6;
      const c2x = p2.x - (p3.x - p1.x) / 6;
      const c2y = p2.y - (p3.y - p1.y) / 6;
      line += ` C ${c1x.toFixed(2)} ${c1y.toFixed(2)}, ${c2x.toFixed(2)} ${c2y.toFixed(2)}, ${p2.x.toFixed(2)} ${p2.y.toFixed(2)}`;
    }
    const area = `${line} L ${W} ${height} L 0 ${height} Z`;
    return { line, area, max };
  });
</script>

<svg
  viewBox={`0 0 ${W} ${height}`}
  preserveAspectRatio="none"
  class="h-full w-full overflow-visible"
  style={`height:${height}px`}
  aria-hidden="true"
>
  <defs>
    <linearGradient id={`${id}-fill`} x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="var(--tf-accent)" stop-opacity="0.30" />
      <stop offset="65%" stop-color="var(--tf-mint)" stop-opacity="0.10" />
      <stop offset="100%" stop-color="var(--tf-mint)" stop-opacity="0" />
    </linearGradient>
    <linearGradient id={`${id}-line`} x1="0" y1="0" x2="1" y2="0">
      <stop offset="0%" stop-color="var(--tf-accent-deep)" />
      <stop offset="35%" stop-color="var(--tf-accent)" />
      <stop offset="100%" stop-color="var(--tf-mint-soft)" />
    </linearGradient>
    <filter id={`${id}-glow`} x="-20%" y="-80%" width="140%" height="260%">
      <feGaussianBlur stdDeviation="3.2" result="blur" />
      <feMerge>
        <feMergeNode in="blur" />
        <feMergeNode in="SourceGraphic" />
      </feMerge>
    </filter>
  </defs>

  {#each [0.25, 0.6, 1] as g (g)}
    <line
      x1="0"
      x2={W}
      y1={height * g}
      y2={height * g}
      stroke="rgba(255,255,255,0.055)"
      stroke-width="1"
      stroke-dasharray="2 4"
      vector-effect="non-scaling-stroke"
    />
  {/each}

  <path d={geometry.area} fill={`url(#${id}-fill)`} />
  <path
    d={geometry.line}
    fill="none"
    stroke={`url(#${id}-line)`}
    stroke-width="1.8"
    stroke-linecap="round"
    vector-effect="non-scaling-stroke"
    filter={`url(#${id}-glow)`}
  />
</svg>
