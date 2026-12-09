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
          items: [
            { label: 'AIR-eda について', slug: 'docs/overview' },
            { label: 'インストールと起動', slug: 'docs/installation' },
            { label: 'クイックスタート', slug: 'docs/quickstart' },
          ],
        },
        {
          label: 'エディタと設計環境',
          items: [
            { label: '回路図・PCB・3D ビュー', slug: 'docs/editors' },
            { label: '部品ライブラリーと KiCad 連携', slug: 'docs/libraries' },
            { label: 'ローカル保存・Git・クラウド同期', slug: 'docs/workspace' },
          ],
        },
        {
          label: 'AI 駆動回路設計',
          items: [
            { label: 'MCP 接続とエージェント設計', slug: 'docs/ai-mcp' },
          ],
        },
        {
          label: '解析とシミュレーション',
          items: [
            { label: '回路シミュレーション (SPICE)', slug: 'docs/circuit-simulation' },
            { label: 'DC・熱・3D 電磁界解析 (FDTD)', slug: 'docs/board-analysis' },
          ],
        },
        {
          label: '製造検証と CAD 協調',
          items: [
            { label: 'DRC・JLCDFM・製造データ出力', slug: 'docs/drc-jlcdfm' },
            { label: '他 CAD との協調設計 (SolidCraft)', slug: 'docs/cad-collaboration' },
          ],
        },
        {
          label: 'サンプルプロジェクト',
          items: [
            { label: 'サンプル一覧と開き方', slug: 'docs/samples' },
          ],
        },
        {
          label: 'アーキテクチャと利用条件',
          items: [
            { label: 'Rust アーキテクチャ', slug: 'docs/architecture' },
            { label: 'ベータ版とライセンス', slug: 'docs/license' },
          ],
        },
      ],
    }),
  ],
});
