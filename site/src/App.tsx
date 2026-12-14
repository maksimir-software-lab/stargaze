import { Headline } from "./components/Headline";
import { Screenshot } from "./components/Screenshot";
import { Starfield } from "./components/Starfield";
import { APP_VERSION, DOWNLOAD_URL, IS_DOWNLOAD_AVAILABLE, MINIMUM_MACOS_VERSION } from "./config";

const Download = () => (
  <div class="download">
    {IS_DOWNLOAD_AVAILABLE ? (
      <>
        <a
          class="button"
          href={DOWNLOAD_URL}
          download={`Stargaze-${APP_VERSION}.dmg`}
          aria-describedby="requirements install"
        >
          Download for Mac
          <span aria-hidden="true">↓</span>
        </a>
        <p id="requirements" class="meta">
          Free · Version {APP_VERSION} · macOS {MINIMUM_MACOS_VERSION}+ on Apple silicon
        </p>
        <p id="install">
          Open the downloaded .dmg and drag Stargaze to Applications.
        </p>
      </>
    ) : (
      <>
        <p>The Mac download isn’t available yet.</p>
        <p class="meta">Requires macOS {MINIMUM_MACOS_VERSION} or later on Apple silicon.</p>
      </>
    )}
  </div>
);

export const App = () => (
  <div class="page" id="top">
    <Starfield />
    <header class="navigation">
      <a class="brand" href="#top">
        <img src={`${import.meta.env.BASE_URL}icon.png`} alt="" width="34" height="34" />
        Stargaze
      </a>
      <a class="preview-link" href="#sky">
        View screenshots
      </a>
    </header>
    <main>
      <section class="intro">
        <Headline level="h1" lines={["The night sky,", "live."]} />
        <p class="subtitle">
          See what’s above your horizon now or skip ahead to plan a night under the stars.
        </p>
        <Download />
      </section>
      <Screenshot />
    </main>
    <footer>
      <span>
        © 2026 Nico Möhn · <a href="https://github.com/maksimir-software-lab/stargaze">GitHub</a>
      </span>
      <span class="credits">
        Stars from HYG and ESA Gaia DR3 · Deep sky from OpenNGC · Milky Way from ESA/Gaia/DPAC · Satellites from
        CelesTrak · Maps © OpenStreetMap contributors
      </span>
    </footer>
  </div>
);
