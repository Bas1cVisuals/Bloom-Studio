/**
 * Bloom Studio Website — Ad & Sponsor Config
 * Shows Patreon + GitHub Sponsors links while `enabled` is false.
 * Flip `enabled: true` after filling in a live Google AdSense publisher ID.
 */
window.BLOOM_ADS = {
  enabled: false,
  publisherId: "ca-pub-0000000000000000",
  support: {
    patreon: "https://www.patreon.com/RiteshBera",
    githubSponsors: "https://github.com/sponsors/Bas1cVisuals",
  },
  slots: {
    heroBanner: {
      id: "0000000001",
      label: "Support Bloom Studio",
      houseTitle: "Free, MIT-licensed, and ~3.1 MB native Rust across Windows, Linux, and macOS.",
      houseCta: "Support on Patreon",
    },
    midBanner: {
      id: "0000000002",
      label: "Independent project",
      houseTitle: "Built and maintained by Ritesh Bera (BAS1C VISUALS). No accounts, no tracking, no background browser.",
      houseCta: "Back on Patreon",
    },
  },
};
