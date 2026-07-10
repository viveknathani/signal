1. [x] Build the macOS tray/menu bar shell in Tauri.
2. [x] Decide whether the dashboard opens as a popover-style window or a standard app window.
3. [x] Make clicking the menu bar item open the Signal dashboard reliably.
4. [x] Keep the dashboard fast to open from the menu bar with live state already hydrated.
5. [x] Preserve the single-writer runtime architecture while adding menu bar behavior.
6. [x] Confirm the selected interface flow works cleanly from launch through live updates.
7. [x] Continue showing real throughput, interface, and connectivity data from Rust collectors.
8. [x] Define the exact threshold logic for red, green, and yellow traffic-light states.
9. [x] Show live download and upload activity in the taskbar using traffic-light states.
10. [x] Render the taskbar indicator red when download is meaningfully higher than upload.
11. [x] Render the taskbar indicator green when upload is meaningfully higher than download.
12. [x] Render the taskbar indicator yellow when download and upload are roughly neutral.
13. [x] Keep Signal running as a launch-at-login menu bar app when the dashboard is closed, without a Dock icon.
14. [ ] Add a compact summary area that highlights current speed, interface, and health.
15. [ ] Improve the interfaces panel so the selected interface is obvious and elegant.
16. [ ] Improve the connectivity panel so each probe feels useful at a glance.
17. [ ] Define empty, loading, degraded, and disconnected visual states for the dashboard.
18. [ ] Establish a stronger visual system with better color tokens, surfaces, and contrast.
19. [ ] Refine layout, spacing, typography, and visual hierarchy across the dashboard.
20. [ ] Make the dashboard feel intentional and premium rather than generic.
21. [ ] Add a throughput history graph for download and upload over time.
22. [ ] Decide whether the second graph should focus on connectivity health, probe latency, or packet activity.
23. [ ] Add the second graph once its metric is chosen.
24. [ ] Keep in-memory history bounded while allowing the graphs to feel continuous and live.
25. [ ] Make graph rendering smooth and readable at both compact and expanded sizes.
26. [ ] Verify the app works well on both smaller laptop screens and larger desktop displays.
27. [ ] Review the dashboard copy and labels so everything feels deliberate and concise.
28. [ ] Keep the UI grounded in real values only; avoid placeholders unless explicitly marked.
29. [ ] Explore logo directions that feel minimal, native, and distinctive.
30. [ ] Decide on final brand direction for the app name, mark, and iconography.
31. [ ] Add a minimal Signal logo.
32. [ ] Add a proper app icon set once the logo direction is chosen.
33. [ ] Polish animations and transitions so the app feels calm and sharp.
34. [ ] Add screenshot-worthy finishing polish once the main menu bar and dashboard flows are complete.
35. [ ] Ship Signal as a polished native macOS menu bar app.
36. [ ] README
37. [ ] Docs
