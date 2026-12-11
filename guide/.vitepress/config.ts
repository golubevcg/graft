// Graft's guide, published at https://golubevcg.github.io/graft/ by .github/workflows/pages.yml.
// To read it while writing: cd guide, npm install once, then npm run dev.
import { defineConfig } from 'vitepress';

const REPO = 'https://github.com/golubevcg/graft';

export default defineConfig({
  title: 'Graft',
  description:
    'A free photo editor with nodes and branches. Try another look without losing the one you have.',
  lang: 'en-GB',
  // GitHub Pages serves the site from golubevcg.github.io/graft. The pages stay at the top level,
  // because Graft 0.1.0 links to /graft/licences.html and the release notes to /graft/install.html.
  base: '/graft/',
  cleanUrls: true,
  lastUpdated: true,
  head: [['link', { rel: 'icon', type: 'image/svg+xml', href: '/graft/icon.svg' }]],
  themeConfig: {
    logo: '/icon.svg',
    nav: [
      // Every page but the home page is part of the guide.
      { text: 'Guide', link: '/install', activeMatch: '^/(?!$)' },
      { text: 'Download', link: `${REPO}/releases/latest` },
    ],
    sidebar: [
      {
        text: 'Getting started',
        items: [
          { text: 'Install', link: '/install' },
          { text: 'Your first edit', link: '/first-edit' },
        ],
      },
      {
        text: 'Using Graft',
        items: [
          { text: 'Photos and folders', link: '/photos' },
          { text: 'Looking at a photo', link: '/viewer' },
          { text: 'Nodes', link: '/nodes' },
          { text: 'Branches', link: '/branches' },
          { text: 'Presets', link: '/presets' },
          { text: 'Masks', link: '/masks' },
          { text: 'Crop & Level', link: '/crop' },
          { text: 'Film', link: '/film' },
          { text: 'Export', link: '/export' },
        ],
      },
      {
        text: 'Reference',
        items: [
          { text: 'Every node', link: '/node-list' },
          { text: 'Keyboard and mouse', link: '/shortcuts' },
          { text: 'RAW files and colour', link: '/raw' },
          { text: 'Where things are kept', link: '/files' },
          { text: 'Problems and limits', link: '/troubleshooting' },
        ],
      },
      {
        text: 'The project',
        items: [
          { text: 'Build and contribute', link: '/contributing' },
          { text: 'Licences', link: '/licences' },
        ],
      },
    ],
    outline: [2, 3],
    search: { provider: 'local' },
    socialLinks: [{ icon: 'github', link: REPO }],
    editLink: { pattern: `${REPO}/edit/main/guide/:path`, text: 'Edit this page on GitHub' },
    footer: { message: 'Free software under the GNU General Public License 3.0.' },
  },
});
