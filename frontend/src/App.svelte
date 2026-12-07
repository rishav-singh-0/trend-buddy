<script lang="ts">
  import { onMount } from 'svelte'

  let status = $state('Checking database…')

  onMount(() => {
    fetch('/api/health', { cache: 'no-store' })
      .then((response) => {
        if (response.ok) status = 'Database connected'
        else if (response.status === 503) status = 'Database unavailable'
        else status = 'API unavailable'
      })
      .catch(() => {
        status = 'API unavailable'
      })
  })
</script>

<main>
  <h1>Trend Buddy</h1>
  <p role="status">{status}</p>
</main>

<style>
  :global(body) {
    margin: 0;
    background: #eef3f8;
    color: #142b41;
    font-family: 'Avenir Next', system-ui, sans-serif;
  }

  main {
    max-width: 42rem;
    margin-inline: auto;
    padding: clamp(3rem, 12vw, 8rem) 1.5rem 3rem;
  }

  h1 {
    margin: 0;
    font-size: clamp(2.5rem, 8vw, 4rem);
    line-height: 1.1;
    letter-spacing: -0.05em;
  }

  p {
    border-block-start: 1px solid #9eafbf;
    padding-block-start: 1rem;
  }
</style>
