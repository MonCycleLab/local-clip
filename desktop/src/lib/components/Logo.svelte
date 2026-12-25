<script lang="ts">
  // Logo/Symbol: gradient tile + glyph. 24 px in the header,
  // 64 px in the Empty hero.
  import glyph from "$lib/icons/logo-glyph.svg";
  import glyph64 from "$lib/icons/logo-glyph-64.svg";
  let { size = 24 }: { size?: 24 | 64 } = $props();
</script>

<div class="logo" style:width="{size}px" style:height="{size}px" style:border-radius="{size === 64 ? 14.933 : 5.6}px">
  <img class="glyph" src={size === 64 ? glyph64 : glyph} alt="" />
</div>

<style>
  .logo {
    position: relative;
    flex-shrink: 0;
    overflow: hidden;
    background-image: linear-gradient(135deg, rgb(34, 209, 160) 14.286%, rgb(11, 94, 138) 85.714%);
  }
  .glyph {
    position: absolute;
    top: 10.83%;
    right: 11.67%;
    bottom: 12.5%;
    left: 11.67%;
    width: 76.66%;
    height: 76.67%;
  }
</style>
