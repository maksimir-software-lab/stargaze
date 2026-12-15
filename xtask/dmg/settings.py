from pathlib import Path

app = Path(defines["app"])
files = [str(app)]
symlinks = {"Applications": "/Applications"}
icon = str(app / "Contents/Resources/Stargaze.icns")
background = str(app.parent / "installer.png")
window_rect = ((180, 140), (620, 380))
icon_locations = {app.name: (163, 176), "Applications": (457, 176)}
icon_size = 116
text_size = 14
format = "UDZO"
