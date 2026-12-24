# v0.4.0 手动测试清单（Mac / Windows）

> 按方案 §10.3 整理。这里只列**需要在真机上点界面、看界面、前台操作或看手感**的项；自动化测试和命令行验证见 `test-record.md`。
> 每项写了怎么操作、看到什么算通过。做完在「结果」里打勾或写现象。验收编号对应 `prd.md` 的验收标准和方案 §10.2。

## 安装包

| 平台 | 包 | 在哪里 |
|---|---|---|
| Mac | `LocalClip_0.4.0_aarch64.dmg`：Apple Development 签名、不公证（D28），只有 arm64（D35），请在 Apple 芯片的 Mac 上测 | GitHub Actions 每次运行的 artifact `localclip-desktop-macos-latest`（保留 14 天），或用 `scripts/build_macos_app.sh` 构建（产物在 `desktop/src-tauri/target/release/bundle/dmg/`）。请用含 T12 修复（重复连接）之后的提交出的包。CI 出的 dmg 没有 Apple Development 签名（runner 上没有证书），首次打开同样要在「隐私与安全性」里放行；要测钥匙串和签名相关的项（M1、M8）请用脚本构建的签名包 |
| Windows | `LocalClip_0.4.0_x64_en-US.msi`：未签名（D23） | GitHub Actions 每次运行的 artifact `localclip-desktop-windows-latest`（保留 14 天），或在 Windows 上跑 `scripts\build_windows_app.bat`。请用含 T12 修复之后的提交出的包 |

## 准备

- **CLI 对端**（有些项要一个第三方设备，用 CLI 代替）：在 Mac 上
  `cd core && cargo run --release --bin localclip -- serve --name mac-cli --code <6 位码>`，
  在它的终端里输入一行文本回车就是「复制」，收到的内容会打印成 `[clip from …]` / `[image from …]`。
- **Mac 干净状态**（验收 1 前做一次）：
  ```
  security delete-generic-password -s com.localclip.desktop -a group-code
  rm -rf ~/Library/Application\ Support/com.localclip.desktop
  tccutil reset All com.localclip.desktop
  ```
- **Windows 干净状态**：没装过 LocalClip，防火墙里没有手动放行过它。
- 两台机器连同一个 Wi‑Fi（同一网段）。
- **Windows 的网络须设为专用**（设置 → 网络 → 属性 → 专用）。防火墙规则只在专用网络放行；公用网络只在 W17 里测。

---

## Mac 清单

| # | 项目 | 怎么操作 | 通过标准 | 结果 |
|---|---|---|---|---|
| M1 | 第一次打开未公证的包（D28） | 打开 dmg，把 LocalClip 拖进「应用程序」，双击打开 | 第一次会被系统拦下（「无法验证开发者」之类），这是预期的。到「系统设置 → 隐私与安全性」底部点「仍要打开」后能启动。记下提示原文 | [ ] |
| M2 | 首次打开 + 入组（验收 1，录屏） | 干净状态下打开：面板出现。Mac 点「New group」，Windows 输入 6 位码；从 Windows 点下最后一位（满 6 位自动提交）开始计时 | Mac 和 Windows 第一次打开都是 Empty（「Start a group」）；Mac 显示 6 位码；5 秒内双方设备列表都看到对方。第一次发现设备时 Mac 弹「本地网络」授权框，点允许（记下弹框表现） | [ ] |
| M3 | 文本双向（验收 2） | Mac 和 Windows 各复制一段文本，到对面直接粘贴，双向各 5 次 | 每次 2 秒内对面能粘出同样内容 | [ ] |
| M4 | 图片（验收 3） | ① 在 Mac 上截图（⌘⇧⌃4 截到剪贴板）到 Windows 粘贴；② 复制一张 10 MB 以上的 PNG 双向各一次；③ 复制一张超过 32 MB 的图 | ①② 对面能直接粘贴出图；③ 不同步，面板底部出现黄色 Toast「Image too large to sync (max 32 MB).」（和设计稿一致） | [ ] |
| M5 | 不回弹、最近列表（验收 4） | 做完 M3、M4 后打开面板截图 Recent | 最近列表最多 3 条，没有重复条目；收到的内容来源写对方设备名，自己复制的写本机 | [ ] |
| M6 | 常驻（验收 5） | 关掉面板（点别处或 Esc）后，Windows 复制文本到 Mac 粘贴；然后点面板底栏电源按钮或托盘菜单「Quit LocalClip」 | 面板关着时照常同步；退出后「活动监视器」里搜 LocalClip 没有进程（也没有它的 WebContent 进程），Windows 设备列表里 Mac 消失 | [ ] |
| M7 | 同步开关（验收 6） | 面板组卡片里关掉 Sync，两边各复制一次；再打开 Sync 各复制一次 | 关掉时状态行「Sync paused」、标签「Paused」，两边都收不到；打开后恢复 | [ ] |
| M8 | 重启电脑后保持（验收 9） | 退出重开一次；再重启电脑一次 | 都自动回到原组、不用重新输码。（`state.json` 里没有码、日志里没有码和组指纹，已用命令行查过，见 `test-record.md`） | [ ] |
| M9 | 剪贴板权限界面（验收 10 ②） | 需要从源码跑带调试开关的构建（发布包里没有这个开关）：`cd desktop && LOCALCLIP_FAKE_ACCESS_BEHAVIOR=ask npx tauri dev`；之后再用 `alwaysDeny`、`default` 各跑一次；`default` 再加 `LOCALCLIP_FAKE_READ_DELAY_MS=1500` 跑一次（模拟系统弹框等用户，D37）。每次打开面板和设置页截图 | `ask`：主面板组卡片下黄色提示「LocalClip can't read what you copy on this Mac.」+ 链接「Set up access」（点了进设置页）；设置页提示块按钮「Allow access」，点一下后（模拟值还是 ask）按钮变成「Open System Settings」。`alwaysDeny`：直接是「Open System Settings」。`default`（无延迟）：一直正常、复制多少次都没有提示。`default` + 1500 ms 延迟：复制两次后出现提示和「Allow access」（防反复弹框保护）；点 Allow access 后（延迟仍在）按钮变成「Open System Settings」，旁边有次要按钮「Try again」；用 `LOCALCLIP_DEBUG_STDIN=1` 起的话输入 `read-delay 0` 再点 Try again，回到正常。T8 已用无头渲染和设计稿比过，这里看真窗口 | [ ] |
| M10 | 27.3 默认状态无提示（验收 10 ③） | 正常使用 M3、M4 的过程中留意 | 全程没有系统的剪贴板权限弹框，面板里也没有权限提示，同步正常 | [ ] |
| M11 | 开机自启（验收 11、F6） | 设置 → General 打开「Launch at login」，重启电脑 | 登录后菜单栏出现 LocalClip 图标、面板不弹出；Windows 设备列表里看到 Mac；「系统设置 → 通用 → 登录项」里有 LocalClip | [ ] |
| M12 | 旧版提示的样子（验收 13） | Mac 在组里时，用 v1 的 CLI 以同一组码启动（`git worktree add /tmp/lc-v1 ca7e24e && cd /tmp/lc-v1/core && cargo run --release --bin localclip -- serve --name old-cli --code <码>`），打开面板 | 设备列表里 old-cli 副标题「Unknown · Needs update」、黄点；组卡片下黄色提示「old-cli is running an older LocalClip. Update it to sync.」；它不算在「N devices syncing」里（和设计稿一致） | [ ] |
| M13 | 加入时的状态（补充） | 设置 → Join another group，输入一个没有任何设备在用的合法码 | 显示「Waiting for devices in this group」，不显示已连接；下面有说明「Not seeing your other computer? / Allow LocalClip in System Settings → Privacy & Security → Local Network.」（在「Allow LocalClip in」前换行） | [ ] |
| M14 | 组管理（补充） | ① 在设备行上悬停 → 「…」→「Stop syncing」，确认；② 设置 → Start a new group，确认 | ① 和那台设备互相收不到，其他设备不受影响；② Mac 换了新码，旧组的设备看不到 Mac，在它们上面输入新码后恢复 | [ ] |
| M15 | 睡眠唤醒（补充） | Mac 合盖睡眠 1 分钟再打开 | 不用等 15 秒超时，唤醒后很快恢复同步（对面复制能马上粘贴） | [ ] |
| M16 | 和其他 App 真实复制粘贴 | 浏览器、备忘录、预览、微信等之间复制文本、截图、大图 | 对面都能粘贴；本机自己的复制粘贴不受影响 | [ ] |
| M18 | 内存（验收 12，含修复后的大图场景） | ① 打开再关掉一次面板，然后不动它空闲 30 分钟，在「活动监视器 → 内存」里把 LocalClip 和属于它的 WebContent 进程的「内存」加总，截图。② 从 Windows（或 CLI：`@img <路径>`）发一张 30 MB 左右（不超过 32 MB）的 PNG 到 Mac，确认 Mac 能粘贴出来，然后**空闲 30 分钟**（期间不复制别的东西），再按 ① 的方法加总、截图 | ① 和 ② 都 **≤ 80 MB**。② 是修复后（`ea085d3`）大图场景的正式数字：修复前这个场景空闲 30 分钟是 121 MB；修复后只测到收完图 90 秒时约 72 MB、连收 3 张不再增长 | [ ] |
| M17 | 深色模式（D34） | 系统设置 → 外观 切到深色，打开面板和设置页；再切回浅色 | 面板和设置页跟着变；颜色和设计稿的 Dark 变量一致（组卡片在深色下变成浅底深字，这是设计稿里 `bg/inverse` 的设计） | [ ] |
| M19 | macOS 15.x / 26.x 默认状态（D37、T13） | 有 macOS 15.x 或 26.x 的 Mac 时：干净安装后不改任何剪贴板权限设置，入组后连续复制 10 段不同的文本 | 10 段都能在对面粘贴；面板里不出现 Allow access 提示块；记下系统有没有弹框。正式公开发布前要做，不挡 v0.4.0 合并 | [ ] |
| F1 | 面板顶部 | 点托盘打开面板：点右上角齿轮进设置页、左上角返回；按住顶部区域拖动；按 Esc | 齿轮进设置、返回回主面板；拖不动窗口（`setMovable(false)`）；Esc 收起面板（设置页里 Esc 先返回） | [ ] |
| F2 | 托盘左键开关 | 连续点托盘图标 5 次 | 面板在托盘正下方交替出现和收起，托盘图标一直在 | [ ] |
| F3 | 失焦收起、60 秒后销毁 | 打开面板后点桌面其他地方，等 70 秒，再点托盘 | 失焦即收起；70 秒后活动监视器里 LocalClip 的 WebContent 进程已退出、LocalClip 还在；再点托盘能重新打开 | [ ] |
| F4 | 托盘菜单 | 右键托盘，点「Open LocalClip」；再右键点「Quit LocalClip」 | Open 打开面板；Quit 后进程消失，对端立即看到本机离线 | [ ] |
| F5 | 面板底栏电源按钮 | 点面板右下角的电源按钮 | 同 F4 的 Quit | [ ] |
| F6 | 开机自启 | 见 M11 | 见 M11 | [ ] |
| F7 | 关开 Wi‑Fi、插拔网线（验收 7，录屏） | 关 Wi‑Fi 30 秒再打开；有网线时拔插一次。从关 / 开的那一下开始计时 | 断开后 15 秒内（预期 3 秒左右）标签变「No network」、组卡片「Waiting for Wi‑Fi」、设备列表只剩本机；恢复后 15 秒内自动重连，对面重新出现，不用任何操作 | [ ] |
| F8 | 面板界面和交互（验收 14） | 依次看 Joined / Empty / 设置页；点设备「…」→ Stop syncing、设置里 Start a new group / Join another group；在 Empty 和加入弹框里粘贴 6 位码；改本机名称；开关 Launch at login；点组卡片复制按钮 | 和设计稿的桌面主面板一致（圆角和阴影用系统的，按 §5.3 比）；面板高度随内容变化、不留空白也不截断；弹框和菜单位置正确；粘贴后自动提交；改名后设备列表立即更新；复制按钮短暂显示「Copied」；字体是 Inter / Geist Mono | [ ] |

## Windows 清单

| # | 项目 | 怎么操作 | 通过标准 | 结果 |
|---|---|---|---|---|
| W1 | 安装（未签名，D23） | 双击 MSI | SmartScreen 拦截时点「更多信息 → 仍要运行」能装上；记下拦截的样子 | [ ] |
| W2 | 首次打开 + 入组（验收 1） | 同 M2（Windows 一侧） | 第一次打开是 Empty；入组 5 秒内双方看到对方；记下防火墙有没有弹框（规则安装时已写入，预期不弹） | [ ] |
| W3 | 防火墙规则 | 「高级安全 Windows Defender 防火墙 → 入站规则」里找 LocalClip | 两条：「LocalClip (TCP)」「LocalClip (mDNS)」（UDP 5353），只勾「专用」，程序是 `C:\Program Files\LocalClip\localclip-desktop.exe`。「Edge traversal: Yes」/「边缘遍历：是」是预期的（WiX 3 默认、只在专用网络下生效），不算异常 | [ ] |
| W4 | 文本双向（验收 2） | 同 M3 | 同 M3 | [ ] |
| W5 | 图片（验收 3） | ① 截图（Win+Shift+S）到 Mac 粘贴；② 10 MB 以上的 PNG 双向；③ 超过 32 MB 的图 | 同 M4 | [ ] |
| W6 | 不回弹、最近列表（验收 4） | 同 M5 | 同 M5 | [ ] |
| W7 | 常驻（验收 5） | 反复开关面板 10 次（点托盘、点别处），之后关着面板同步一次；再「Quit LocalClip」 | 托盘图标一直在；面板关着照常同步；退出后任务管理器里没有 `localclip-desktop`，也没有它的 `msedgewebview2` 进程 | [ ] |
| W8 | 同步开关（验收 6） | 同 M7 | 同 M7 | [ ] |
| W9 | 分组隔离（验收 8） | Mac 上用 CLI 以**另一个**组码启动并输入文本；Windows 复制一段文本 | Windows 收不到 CLI 的文本，CLI 也收不到 Windows 的 | [ ] |
| W10 | 重启保持（验收 9） | 退出重开一次；重启电脑一次 | 都自动回到原组；`%APPDATA%\com.localclip.desktop\state.json` 里没有 6 位码（码只在 DPAPI 加密的 `secret.bin` 里） | [ ] |
| W11 | 开机自启（验收 11） | 设置里打开「Launch at login」，重启电脑 | 登录后托盘出现、面板不弹出，Mac 设备列表里看到 Windows | [ ] |
| W12 | 内存（验收 12） | 开关过一次面板后空闲 30 分钟，任务管理器「详细信息」里把 `localclip-desktop` 和它的 `msedgewebview2` 进程的「内存（专用工作集）」加总 | 总计 ≤ 80 MB（截图） | [ ] |
| W13 | 界面（验收 14） | 同 F8，加上：托盘图标、面板弹出位置（贴着托盘）、多显示器下在托盘所在的屏幕弹出、深浅色跟随系统 | 同 F8 | [ ] |
| W14 | 真实局域网发现和换网 | 两台机器在同一 Wi‑Fi 下互相发现；Windows 换到另一个 Wi‑Fi 再换回来 | 能发现、能同步；换回来后 15 秒内自动恢复 | [ ] |
| W15 | 断网状态（`OperStatus`，§7.4） | 拔网线 / 关 Wi‑Fi 再恢复 | 断开后显示「No network」、设备列表只剩本机；恢复后自动重连 | [ ] |
| W16 | 和其他 App 真实复制粘贴 | 浏览器、记事本、画图、微信等 | 同 M16 | [ ] |
| W17 | 公用网络 | 把 Windows 当前 Wi‑Fi 改成「公用」（设置 → 网络 → 属性 → 公用），退出重开 LocalClip，等 30 秒；再改回「专用」 | 公用时 Mac 连不上 Windows（防火墙不放行，预期如此）；Windows 面板在 Waiting for devices 时，组卡片下方显示「Not seeing your other computer? Set this network to Private in Windows Settings.」，位置和样式同 Mac 的本地网络提示；改回专用后 15 秒内双方看到对方。防火墙里 LocalClip 的规则仍只勾「专用」 | [ ] |
| W18 | 面板开着时点托盘 | 面板开着时点托盘图标 5 次（每次等面板收起后隔 1 秒再点） | 每次点击都只是收起面板，不会收起后立刻又弹出来；面板关着时点托盘能正常打开 | [ ] |

> 方案 §10.3 里「真实剪贴板那一步 SKIPPED 时才加」的图片回弹项：CI 上 Windows 的真实剪贴板测试是 **PASSED**，所以不加；如果以后 CI 报 SKIPPED，就在 Windows 上补测一次图片不回弹。

> **长时间测试和真实剪贴板**：长时间运行、会读写系统剪贴板的测试（比如内存测试）会把这台机器上别的 App 复制的内容同步出去。要么换成假的剪贴板，要么只在没人用这台机器时跑。
