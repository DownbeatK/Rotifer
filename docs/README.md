# Rotifer website

A plain HTML page with no scripts and no build step. GitHub Pages can publish
it from the `docs` folder on `main`.

## Replace the screenshots

The pictures in `images/` show the real app with a simulated camera. To use your
own, save them as PNG files over these, keeping the same names:

| File | Shows |
| --- | --- |
| `images/measure.png` | Measurements on a specimen (the large picture at the top) |
| `images/record.png` | Recording a video |
| `images/calibrate.png` | Calibrating with a ruler slide |

Any size works. About 1600 pixels wide is sharp enough and loads quickly.

When all three are replaced, delete the paragraph marked `SIMULATED` in
`index.html`. If a picture shows something different, update its `alt` text and
caption there too.

## Add the logo

Save it as `images/logo.svg` and follow the two comments marked `LOGO` in
`index.html`.
