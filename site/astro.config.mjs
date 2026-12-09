import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

export default defineConfig({
  site: 'https://bolitecenv.github.io',
  base: '/air-eda-source',
  integrations: [
    starlight({
      title: 'AIR-eda',
      description: 'MCP・SPICE・DC/熱/3D電磁界解析・JLCDFM・STEP出力を内蔵した Rust 製ローカル EDA のドキュメント。',
      defaultLocale: 'root',
      locales: {
        root: {
          label: '日本語',
          lang: 'ja',
        },
        en: {
          label: 'English',
          lang: 'en',
        },
      },
      logo: {
        src: './src/assets/logo.svg',
        replacesTitle: false,
      },
      favicon: '/favicon.svg',
      head: [
        {
          tag: 'script',
          content: `if (!localStorage.getItem('starlight-theme')) { localStorage.setItem('starlight-theme', 'light'); document.documentElement.dataset.theme = 'light'; }`,
        },
      ],
      social: [
        { icon: 'github', label: 'GitHub', href: 'https://github.com/bolitecenv/air-eda-source' },
      ],
      customCss: [
        './src/styles/starlight-custom.css',
      ],
      sidebar: [
        {
          label: 'はじめに',
          translations: { en: 'Getting Started' },
          items: [
            { label: 'AIR-eda について', translations: { en: 'Overview' }, slug: 'docs/overview' },
            { label: 'インストールと起動', translations: { en: 'Installation' }, slug: 'docs/installation' },
            { label: 'クイックスタート', translations: { en: 'Quickstart' }, slug: 'docs/quickstart' },
          ],
        },
        {
          label: 'エディタと設計環境',
          translations: { en: 'Editors & Workspace' },
          items: [
            { label: '回路図・PCB・3D ビュー', translations: { en: 'Schematic, PCB & 3D' }, slug: 'docs/editors' },
            { label: '部品ライブラリーと KiCad 連携', translations: { en: 'Parts Libraries & KiCad' }, slug: 'docs/libraries' },
            { label: 'ローカル保存・Git・クラウド同期', translations: { en: 'Local Storage, Git & Cloud' }, slug: 'docs/workspace' },
          ],
        },
        {
          label: 'AI 駆動回路設計',
          translations: { en: 'AI-Driven Design' },
          items: [
            { label: 'MCP 接続とエージェント設計', translations: { en: 'MCP & Agent Workflow' }, slug: 'docs/ai-mcp' },
          ],
        },
        {
          label: '解析とシミュレーション',
          translations: { en: 'Simulation & Analysis' },
          items: [
            { label: '回路シミュレーション (SPICE)', translations: { en: 'Circuit Simulation (SPICE)' }, slug: 'docs/circuit-simulation' },
            { label: 'DC・熱・3D 電磁界解析 (FDTD)', translations: { en: 'DC, Thermal & 3D EM (FDTD)' }, slug: 'docs/board-analysis' },
          ],
        },
        {
          label: '製造検証と CAD 協調',
          translations: { en: 'Manufacturing & CAD' },
          items: [
            { label: 'DRC・JLCDFM・製造データ出力', translations: { en: 'DRC, JLCDFM & Outputs' }, slug: 'docs/drc-jlcdfm' },
            { label: '他 CAD との協調設計 (SolidCraft)', translations: { en: 'CAD Collaboration (SolidCraft)' }, slug: 'docs/cad-collaboration' },
          ],
        },
        {
          label: 'サンプルプロジェクト',
          translations: { en: 'Samples' },
          items: [
            { label: 'サンプル一覧と開き方', translations: { en: 'Sample Projects' }, slug: 'docs/samples' },
          ],
        },
        {
          label: 'アーキテクチャと利用条件',
          translations: { en: 'Architecture & License' },
          items: [
            { label: 'Rust アーキテクチャ', translations: { en: 'Rust Architecture' }, slug: 'docs/architecture' },
            { label: 'ベータ版とライセンス', translations: { en: 'Beta Status & License' }, slug: 'docs/license' },
          ],
        },
      ],
    }),
  ],
});
