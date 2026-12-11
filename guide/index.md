---
layout: home
title: Graft
titleTemplate: A photo editor with branches
hero:
  name: Graft
  text: Branch the edit. Keep every idea.
  tagline: A free photo editor where each step is a node you can reopen. Start a branch partway down to try another look, without losing the one you have. For Windows, with experimental versions for macOS and Linux.
  actions:
    - theme: brand
      text: Get started
      link: /install
    - theme: alt
      text: Download
      link: https://github.com/golubevcg/graft/releases/latest
    - theme: alt
      text: View on GitHub
      link: https://github.com/golubevcg/graft
markdownStyles: false
more:
  - title: Presets you can see through
    details: Point at one to see it on your photo. Click it, and every node it adds stays yours to change.
    link: /presets
  - title: Film
    details: One node exposes, develops and prints a film stock, with its grain and halation.
    link: /film
  - title: Your photos are never changed
    details: RAW from most cameras, with lens corrections, and JPEG, PNG, TIFF and WebP. Edits are kept in a small file beside each photo.
    link: /files
---

<script setup>
import { VPFeatures } from 'vitepress/theme';
</script>

<div class="vp-doc tour">

<img src="./images/hero.webp" loading="lazy" alt="Graft with a photo of dunes open and its nodes on the right">

## Try another look

Start a branch from any node and change what comes after it. The main column stays as it was. Flip between the two with a Switch, or blend them. [How branches work](./branches.md)

<img src="./images/branches.webp" loading="lazy" alt="The dunes in black and white: a branch with Black & White and Film beside the main column, joined again by a Switch">

## Every step stays open

Change the first node after the tenth, switch one off, or see the photo as it was halfway through. Use a node as often as you like, each with its own mask. [How nodes work](./nodes.md)

<img src="./images/masks.webp" loading="lazy" alt="Clarity used only on the sky, with an orange badge for its mask">

## Look closer

Drag the loupe over the photo to check focus and grain while you work. Before and after are a key away. [Looking at a photo](./viewer.md)

<img src="./images/loupe.webp" loading="lazy" alt="A black-and-white photo of a concrete stair tower, with the loupe magnifying the sign at the top">

</div>

<VPFeatures class="more" :features="$frontmatter.more" />
