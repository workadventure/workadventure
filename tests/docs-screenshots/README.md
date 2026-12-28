# Documentation screenshots

The screenshots of `docs/` are taken by Playwright scripts, so that anybody can take them again when the interface changes.
A script is in the same folder as its images:

```
docs/map-building/images/editor/
├── area-editor.shots.mts      takes the three images below
├── area_editor.png
├── focusable_property.png
└── silent_property.png
```

- **A script writes only in its own folder**, and can take several images. Group the images that need the same steps, not
  those of the same page: an image can be used by several pages.
- **It names each image in full**, in plain text: `shot(page, "silent_property.png")`. To find the script of an image, or
  the pages that show it, search its name: `git grep silent_property.png docs`.
- An image that no script names was made by hand. When you retake one, write its script.

This folder holds what the scripts share: the Playwright configuration and `helpers.ts`. The scripts are not tests, and CI
does not run them. The documentation site only reads the `.md` and `.mdx` files of `docs/`.

## Taking the screenshots again

With `play`, `back`, `map-storage`, `redis`, `oidc-server-mock` and `synapse` of the local stack running:

```bash
cd tests
npx playwright test -c docs-screenshots                # every image
npx playwright test -c docs-screenshots area-editor    # only the scripts with "area-editor" in their path
git status ../docs                                     # the images that changed
```

`docs-screenshots` is the folder of the configuration, `tests/docs-screenshots/`. Playwright finds the scripts in `docs/`.
Look at each image before you commit it.

`DEBUG_MODE` must be `false`, as in `.env.template`: otherwise Phaser draws magenta boxes around every Woka. If your `.env`
says `true`, restart `play` without it. The same command without `DEBUG_MODE=false` goes back to your `.env`:

```bash
DEBUG_MODE=false docker compose up -d --no-deps play
```

To use a browser of your computer instead of Playwright's, put its path in `CHROME_PATH`.

## Rules

- English interface, the starter map (`putMap`), the name "David".
- A numbered badge per step (`badge`), with the number of the step in the page, or a red frame around the button to click
  (`frame`).
- Never the green picture of Chromium's fake camera: `enter` turns the camera off. To show somebody on camera, use
  `newCameraPage`, then `Menu.turnOnCamera` after `enter`. It needs `ffmpeg` and reads an image or a clip from the folder
  in `WA_DOC_CAMERAS`. Only show people who agreed to appear in the public documentation.
- No toast, tooltip or loading screen.
- Close a dropdown by clicking next to it: Escape also closes the window it is in.
- When a panel is taller than the window, use `page.setViewportSize`. When the image is mostly the map, a height of 800 or
  900 avoids an empty band below it.
- Fix the script rather than the image: a change made by hand is lost the next time.
