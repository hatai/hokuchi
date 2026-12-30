import { defineConfig } from "blume";

export default defineConfig({
  title: "hokuchi",
  description: "A zero-dependency web framework for Rust and Blood",
  content: { root: "content" },
  github: { owner: "hatai", repo: "hokuchi", dir: "docs" },
  deployment: { site: "https://hatai.github.io", base: "/hokuchi" },
  i18n: {
    defaultLocale: "en",
    locales: [
      { code: "en", label: "English" },
      { code: "ja", label: "日本語" },
    ],
  },
});
