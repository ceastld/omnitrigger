# 单位换算、颜色与常用工具

[快速搜索](README.md) · 在主窗口按 `Ctrl+K` 打开，按 `F1` 查看当前命令的示例。

输入 `10 km to mi` 即可换算。数据单位区分大小写，`B` 表示字节，`b` 表示比特。多条换算见[批量处理](batch.md)。

[单位与候选](#单位与候选) · [数据与下载](#数据与下载) · [电路与波长](#电路与波长) · [节拍与音高](#节拍与音高) · [配速与单价](#配速与单价) · [尺寸与纸张](#尺寸与纸张) · [颜色与对比度](#颜色与对比度)

## 单位与候选

- 输入 `10 km` 或 `8Mbps` 就会显示常见目标单位和换算预览，也可以继续输入 `to` 或 `转`。按方向键选择，再按回车填入完整换算式。
- 用 `PageUp` 和 `PageDown` 浏览更多换算单位。输入目标单位符号的开头可筛选，例如 `1 GiB to Ti` 会列出 `TiB` 和 `Tib`。
- 输入 `10 km to mi` 或 `0xff to dec` 得到结果后，可按 `Tab` 回到目标候选并重选单位或进制。
- 单位可紧跟括号内的算式。例如 `(2**10)B to KiB` 得到 `1 KiB`，`((2 + 1/2) * 2)km to m` 得到 `5000 m`。只输入带单位的算式，也可选择换算目标。
- 输入 `180° to rad`、`1 atm to kPa` 或 `2 MHz to kHz` 可换算角度、压强和频率。压强和频率的单位前缀区分 `m`（毫）与 `M`（兆）。
- 输入 `120 rpm to °/s` 得到 `720 °/s`。角速度可在每分钟转数、每秒转数、弧度和角度速率之间换算，支持 `rpm`、`rev/s`、`rad/s`、`°/s`、`rad/min` 和 `°/min`。
- 输入 `2 ha to 亩` 得到 `30 亩`，输入 `3 市亩 to m²` 得到 `2000 m²`。也可换算平方毫米、平方英寸、平方码和平方英里，例如 `645.16 mm² to in²` 得到 `1 in²`。 [国家统计局公顷与亩换算](https://www.stats.gov.cn/hd/cjwtjd/202302/t20230207_1902270.html) · [NIST 面积换算](https://www.nist.gov/pml/special-publication-811/nist-guide-si-appendix-b-conversion-factors/nist-guide-si-appendix-b9)
- 输入 `500 nm to um` 得到 `0.5 μm`，输入 `125 ns to us` 得到 `0.125 μs`。微米、纳米、微秒和纳秒会优先建议相近量级的单位。
- 输入 `5 ft 10 in to cm` 得到 `177.8 cm`，也可用 `5′10″` 或 `5英尺10英寸` 表示这个长度。输入 `177.8 cm to ft in` 可换算回 `5 ft 10 in`。
- 输入 `10 dC to dF` 可将摄氏温差换成 `18 Δ°F`。也可直接输入 `Δ°C`、`Δ°F` 或 `ΔK`。 [NIST 温差换算表](https://www.nist.gov/pml/special-publication-811/nist-guide-si-appendix-b-conversion-factors/nist-guide-si-appendix-b9)
- 输入 `60′ to °` 可将角分换成 `1 °`。角分和角秒也可分别写作 `arcmin` 和 `arcsec`。 [BIPM《国际单位制手册》表 8](https://www.bipm.org/documents/20126/41483022/SI-Brochure-9.pdf/fcf090b2-04e6-88cc-1149-c3e029ad8232)
- 输入 `30° 15′ 30″ to °` 可把组合角度换算成十进制度，`12.5° to dms` 得到 `12° 30′ 0″`。组合写法中角分与角秒均小于 60，角秒最多显示六位小数。
- 输入 `1度电转MJ` 得到 `3.6 MJ`，输入 `500 mW to W` 得到 `0.5 W`。
- 输入 `3.3 V to mV`、`500 mA to A` 或 `2.2 kΩ to Ω` 可换算电压、电流和电阻。前缀 `m` 表示毫，`M` 表示兆。 [NIST 电气单位和 SI 前缀](https://www.nist.gov/pml/special-publication-811/nist-guide-si-chapter-4-two-classes-si-units-and-si-prefixes)
- 输入 `1000 kg/m³ to g/cm³` 可换算密度，输入 `1 L/min to m³/h` 可换算体积流量，得到 `0.06 m³/h`。
- 输入 `1 kgf to N` 可换算力，得到 `9.80665 N`。输入 `1 g0 to m/s²` 可将标准重力加速度换算为 `9.80665 m/s²`。换算系数见 [NIST SI 指南](https://www.nist.gov/pml/special-publication-811/nist-guide-si-appendix-b-conversion-factors/nist-guide-si-appendix-b9)。
- 输入 `1 lbf·ft to N·m` 可将磅力英尺换算为牛米，得到约 `1.3558179483314 N·m`。也可使用 `lbf·in`、`kgf·m`、`N·cm` 或 `kN·m`。只填写数值和来源单位时可选择目标。 [NIST 力矩与扭矩换算](https://www.nist.gov/pml/special-publication-811/nist-guide-si-appendix-b-conversion-factors/nist-guide-si-appendix-b9)
- 输入 `100 lx to fc` 可将照度从勒克斯换算成英尺烛光，得到 `9.290304 fc`。也支持 `klx` 和 `phot`。 [NIST 照度换算表](https://www.nist.gov/pml/special-publication-811/nist-guide-si-appendix-b-conversion-factors/nist-guide-si-appendix-b9)
- 输入 `100 nit to fL` 可将亮度换算为约 `29.18635 fL`。每尼特等于 `1 cd/m²`，也支持 `cd/ft²`、`sb` 和 `lambert`。 [CIE 亮度单位](https://cie.co.at/eilvterm/17-21-086) · [NIST 光度校准](https://nvlpubs.nist.gov/nistpubs/SpecialPublications/NIST.SP.250-95.pdf)

## 数据与下载

- 输入 `8 Mbps to MB/s` 可换算数据速率，结果为 `1 MB/s`。
- 输入 `1 GiB to [MiB, KiB, Gib]` 可一次得到 `1024 MiB`、`1048576 KiB` 和 `8 Gib`。方括号内最多填写 8 个目标单位，按填写顺序逐行输出。也能在批量换算中使用。
- 用 `数据换算: 9007199254740993 B to KiB` 可得到精确分数 `9007199254740993/1024 KiB`。数据量和数据速率都可用分数或精确算式作为输入，例如 `数据换算: 1 MiB/s to MB/s` 得到 `16384/15625 MB/s`。
- 输入 `数据换算: 1/3 KiB to [B, b, MiB]` 可一次得到 `1024/3 B`、`8192/3 b` 和 `1/3072 MiB`，结果按目标单位的填写顺序逐行输出。
- 用 `数据换算: 单位表 [B,b,MiB] 1/3 KiB` 可在同一张 CSV 表中查看各单位对应的精确数值。数据速率也可用此格式，例如 `数据换算: 单位表 [MB/s,KiB/s] 1 MiB/s`。可在 `处理:` 中用后续步骤继续选列或筛选。
- 输入 `下载: 1 GiB 按 100 Mbps` 可按给定速率估算传输耗时，结果为 `00:01:25.899`。结果取到毫秒。数据量和速率分别识别字节和比特。
- 用 `下载: 精确耗时 1 GiB 按 100 Mbps` 可按给定速率直接得到 `33554432/390625 s`。数据量和速率都可用精确算式，`下载: 精确耗时 1 b 按 3 b/s` 得到 `1/3 s`。
- 用 `下载: 精确速率 1 GiB 用时 60秒 to MiB/s` 得到 `256/15 MiB/s`。`下载: 精确传输量 1/3 MiB/s 用时 3秒 to KiB` 得到 `1024 KiB`。可填精确数据量或速率，时长可用钟表格式、小数或精确分数。省略目标单位时分别用 `b/s` 和 `B`。
- 用 `下载: 剩余耗时 1 GiB 已传 512 MiB 按 4 MiB/s to [s, min]` 可按指定速率得到 `128 s` 和 `32/15 min`。已传量可使用不同数据单位，也可填写已完成的百分比。完成全部时得到零。省略 `to` 时以秒输出。
- 用 `下载: 耗时对照CSV 1 GiB 按 ["4 MiB/s","8 MiB/s","32 MiB/s"]` 可比较多种速率的精确耗时，依次得到 256、128 和 32 秒。支持填写 1 至 16 种速率，也可加 `已传 25%` 只比较剩余耗时，或加 `to min` 更换时间单位。
- 用 `下载: 所需速率 1 GiB 已传 25% 限时 24秒 to MiB/s` 可计算按时传完剩余数据所需的平均速率，得到 `32 MiB/s`。已传量也可写 `256 MiB`，限时须大于零。可加 `to [MiB/s,KiB/s]` 同时查看多个单位。
- 用 `下载: 进度CSV 1 GiB 已传 640 MiB to MiB` 可同时查看总量、已传量、剩余量和完成比例。示例剩余 `384 MiB`，完成比例为 `5/8`，即 `62.5%`。总量须大于零，已传量也可直接填写百分比。
- 用 `下载: 预计剩余 25% 用时 8秒` 可按已完成阶段的平均速度估算还需 `24 s`。完成比例可写成百分比、小数或分数，且须大于零。可用 `to [s, min]` 同时输出不同时间单位。
- 用 `下载: 精确速率 1 GiB 已传 25% 用时 8秒 to MiB/s` 可从实测进度得到平均速率 `32 MiB/s`。已传量也可直接填写为 `256 MiB`，用时须大于零。
- 精确耗时可直接指定多个单位。输入 `下载: 精确耗时 1/3 b 按 1 Gb/s to [ns,秒]` 分两行得到 `1/3 ns` 和 `1/3000000000 s`。省略目标单位时以秒显示。
- 精确速率和传输量可直接使用分数时长。把精确耗时 `1/3 ns` 填入 `下载: 精确速率 1/3 b 用时 1/3 ns to Gb/s` 可反算得到 `1 Gb/s`。
- 输入 `下载: 600 MB 用时 2分钟` 可求平均速率，得到 `5 MB/s · 40 Mbps`。用时也可写成 `02:00` 或 `120s`。
- 输入 `下载: 1 MiB/s 用时 2秒` 可估算传输量，得到 `2.097152 MB · 2 MiB`。结果同时显示十进制和二进制的数据量。

## 电路与波长

- 输入 `电路: 5 V, 20 Ω` 可求出 `250 mA · 1.25 W`，输入 `电路: 12 V, 1.5 A` 得到 `8 Ω · 18 W`。输入同一电阻上的两种电学量，可计算第三种和功率。求电阻时，电压和电流均须为正。 [欧姆定律与电功率](https://openstax.org/books/university-physics-volume-2/pages/9-5-electrical-energy-and-power)
- 输入 `电路: 串联 220 Ω,330 Ω,1 kΩ` 得到 `1.55 kΩ`，输入 `电路: 并联 220 Ω,330 Ω` 得到 `132 Ω`。每组可填 2 至 32 个正电阻值，支持不同数量级的欧姆单位。 [OpenStax 串联与并联电阻](https://openstax.org/books/university-physics-volume-2/pages/10-2-resistors-in-series-and-parallel)
- 输入 `电路: 分压 12 V @ 1 kΩ,2 kΩ` 得到 `8 V`。按理想空载分压电路，结果是第二个电阻两端的电压。电阻值和电压可写带单位的算式。 [科罗拉多大学博尔德分校的分压公式](https://physicslabs.colorado.edu/courses/phys-3330/lab-guides/lab2/)
- 输入 `电路: 负载分压 12 V @ 1 kΩ,2 kΩ,2 kΩ` 得到 `6 V`。第三个电阻是接在第二个电阻两端的负载，结果是负载两端的电压。 [科罗拉多大学博尔德分校的带载模型](https://physicslabs.colorado.edu/courses/phys-3330/lab-guides/lab2/#impacts-of-parallel-impedances)
- 输入 `电路: 分流 6 mA @ 1 kΩ,2 kΩ` 得到 `2 mA`。在 `@` 前填两个并联电阻的总电流，结果是第二个电阻支路的电流。 [MIT 电流分配公式](https://circuits.mit.edu/_static/S23/handouts/lec02a/lecture02a.pdf#page=11)
- 输入 `电路: RC 1 kΩ,1 μF` 可求一阶 RC 电路的时间常数 `1 ms` 和截止频率约 `159.15 Hz`。先填电阻，再填法拉、毫法、微法、纳法或皮法的电容值。 [科罗拉多大学博尔德分校的 RC 滤波实验](https://physicslabs.colorado.edu/courses/phys-3330/lab-guides/lab3/)
- 输入 `电路: RC充电 50% @ 1 kΩ,1 μF` 得到约 `693.15 μs`，即从零充到稳态电压的一半所需的时间。用 `电路: RC放电 25% @ 1 kΩ,1 μF` 得到约 `1.386 ms`，即放电至初始电压四分之一的时间。比例可写成分数，充电比例须小于 100%，放电剩余比例须大于零。 [OpenStax RC 电路](https://openstax.org/books/university-physics-volume-2/pages/10-5-rc-circuits)
- 输入 `电路: RC电容 1 kΩ @ 1 kHz` 得到约 `159.15 nF`，用 `电路: RC电阻 100 nF @ 1 kHz` 得到约 `1.592 kΩ`。在 `@` 前填已知的元件值，可按一阶 RC 模型和截止频率求出另一个元件的理论值。 [科罗拉多大学博尔德分校的截止频率公式](https://physicslabs.colorado.edu/courses/phys-3330/lab-guides/lab3/)
- 用 `电路: RC低通 1 kΩ,1 μF @ 1 kHz` 或 `RC高通` 可求一阶 RC 电路在指定频率下的电压幅值比、分贝增益和相位角。低通取电容两端输出，高通取电阻两端输出。截止频率处的幅值比约为 `0.7071`，低通相位为 `−45°`，高通为 `45°`。 [科罗拉多大学博尔德分校的 RC 滤波实验](https://physicslabs.colorado.edu/courses/phys-3330/lab-guides/lab3/)
- 用 `电路: RC低通表 1 kΩ,1 μF @ ["0 Hz","100 Hz","1 kHz"]` 或 `RC高通表` 可按输入顺序导出多频点响应。频率列表可写 1 至 32 项，结果包括幅值比、分贝增益和相位角。高通在零频率处的相位留空。
- 输入 `电路: 耗电 1.5 kW @ 2h` 得到 `3 kWh`。用功率乘以时长，适用于恒定功率。时长也可写成 `30min` 或 `01:30:00`。结果满 1000 Wh 时用 kWh 表示。
- 输入 `电路: 电池能量 2500 mAh @ 3.7 V` 得到 `9.25 Wh`。计算按安时容量乘以标称电压，容量可填 `Ah` 或 `mAh`。结果满 1000 Wh 时用 kWh 显示。 [FAA 电池能量换算公式](https://www.faa.gov/sites/faa.gov/files/2024-Interactive%20Guide%20to%20Shipping%20Litihum%20Batteries.pdf)
- 输入 `周期: 50 Hz to ms` 得到 `20 ms`，输入 `周期: 2.5 ms to Hz` 得到 `400 Hz`。周期与频率互为倒数，省略目标单位时会按结果大小选择单位。
- 输入 `波长: 2.4 GHz to mm` 可计算真空中的波长，约为 `124.914 mm`。输入 `波长: 500 nm to THz` 可反推频率。默认用真空光速，也可指定传播速度，例如 `波长: 34.3 cm @ 343 m/s to kHz` 得到 `1 kHz`。省略目标单位时会按结果大小选单位。 [NASA 的频率与波长关系](https://science.nasa.gov/learn/basics-of-space-flight/chapter6-2/) · [NIST 真空光速常量](https://www.nist.gov/pml/special-publication-330/sp-330-section-2)
- 用 `批量换算: 波长` 可逐行换算波长或频率，每行可指定不同的传播速度和目标单位。用 `波长对照` 可导出原输入和结果，也可以在 `处理:` 的步骤中写 `"波长:"`，直接换算前一步给出的带单位数值。
- 输入 `波长: 波速 1 kHz @ 34.3 cm` 得到传播速度 `343 m/s`。频率和波长可以交换位置，也可加 `to km/h` 或其他速度单位。

## 节拍与音高

- 输入 `节拍: 120 BPM` 得到每拍 `500 ms`，输入 `节拍: 120 BPM @ 3/2` 得到一拍半的 `750 ms`。用 `节拍: 速度 1.5秒 @ 3` 可反推 `120 BPM`。省略拍数时按一拍计算，结果保留精确分数。 [节拍与 BPM](https://learningmusic.ableton.com/make-beats/beat-and-tempo.html)
- 输入 `节拍: 拍数 90秒 @ 120 BPM` 得到 `180 拍`。在 `@` 两侧填写时长和速度，拍数保留精确分数，例如 `节拍: 拍数 0.75秒 @ 90 BPM` 得到 `9/8 拍`。
- 输入 `分贝: 功率比 100` 或 `分贝: 幅度比 10`，都得到 `20 dB`。输入 `分贝: 转功率比 20 dB` 得到 `100`，用 `转幅度比` 得到 `10`。功率比用 10 倍常用对数，幅度比用 20 倍常用对数，输入可写算式。 [NIST 分贝定义](https://www.nist.gov/pml/special-publication-811/nist-guide-si-chapter-8)
- 输入 `分贝: 叠加 60 dB,60 dB` 得到约 `63.0103 dB`。适用于具有同一参考量、功率可相加的多个分贝值。支持 2 至 128 项和负数分贝值。 [OSHA 分贝叠加公式，附录 B.3](https://www.osha.gov/otm/section-3-health-hazards/chapter-5)
- 输入 `分贝: 功率差 70 dB @ 60 dB` 得到约 `69.5424 dB`。左侧是总值，右侧是待扣除项，两者须使用同一参考量，且总值须大于待扣除项。
- 输入 `分贝: 能量平均 60 dB,70 dB` 得到约 `67.4036 dB`。使用相同参考量的分贝值先按功率求等权平均，再换算回分贝。支持 2 至 128 项。 [OSHA 分贝平均公式，附录 B.3](https://www.osha.gov/otm/section-3-health-hazards/chapter-5)
- 输入 `分贝: 加权平均 60 dB @ 2秒,70 dB @ 1秒` 得到约 `66.0206 dB`。每项用 `@` 写出分贝值和正时长，按持续时间对相同参考量的功率加权。
- 输入 `音高: A4` 或 `音高: MIDI 69` 得到 `A4 · MIDI 69 · 440 Hz`。输入 `音高: 442 Hz` 可查到最近的音名 `A4` 和偏高 `7.85 音分`。采用 A4 为 440 Hz 的十二平均律，支持 MIDI 0 至 127，以及 `#`、`b`、`♯`、`♭`。结果中的音名统一用升号表示。 [UNSW 音名、MIDI 编号与频率换算](https://newt.phys.unsw.edu.au/jw/notes.html)
- 输入 `音高: 转调 Bb3 @ 2` 可把音高升两个半音，得到 `C4`。用 `音高: 音程 C4 @ G4` 可算出 `7 半音 · 700 音分`，交换两端会反转正负号。音高可写音名或 MIDI 编号。
- 输入 `音高: 音分差 A4 @ 442 Hz` 得到 `+7.85 音分`。在 `@` 左侧写参考音高，右侧写待比较的音高，两侧均可填写音名、MIDI 编号或带单位的频率。 [UNSW 的音分与频率比](https://newt.phys.unsw.edu.au/jw/notes.html)
- 输入 `音高: 音分移调 442 Hz @ -1200` 得到 `221 Hz`。起始音高可以写音名、MIDI 编号或频率，移调量支持小数音分和算式。

## 配速与单价

- 输入 `配速: 10 km 用时 52:30` 得到 `5:15 /km · 8:27 /mi`。配速按最近的整秒显示。也可用 `配速: 12 km/h` 将速度换成配速，或用 `配速: 5:00 /km` 换算为公里时速和英里时速。用时支持两段的分:秒、三段的时:分:秒以及 `52分30秒`。
- 输入 `油耗: 7.5 L/100 km` 得到 `31.36 mpg US · 37.66 mpg UK`。用 `油耗: 32 mpg-us to L/100 km` 得到 `7.35 L/100 km`。英里每加仑可用 `mpg-us` 或 `mpg-uk` 指定制式，也支持 `km/L`，结果保留两位小数。单独换算容量时，`1 impgal to L` 得到 `4.54609 L`。 [NIST 油耗换算](https://www.nist.gov/pml/special-publication-811/nist-guide-si-appendix-b-conversion-factors/nist-guide-si-appendix-b9)
- 输入 `单价: 36 元 / 750 g to kg` 得到 `48 元 / kg`，也可以指定分量，例如 `单价: 37.5 元 / 750 g to 500 g` 得到 `25 元 / 500 g`。支持长度、重量、时间、面积、体积、数据量和能量单位，结果沿用输入的货币符号或代码。
- 输入 `人民币: 1409.50` 得到 `人民币壹仟肆佰零玖元伍角整`。支持 0 至 999,999,999,999.99 元、小数点后最多两位，以及用逗号分隔的千位。 [《支付结算办法》附一](https://policy.mofcom.gov.cn/claw/clawContent.shtml?id=38763)

## 尺寸与纸张

- 输入 `12 pt to px` 得到 `16 px`。搜索框按 CSS 绝对长度比例换算像素 `px`、点 `pt`、派卡 `pc` 和四分之一毫米 `Q`。 [W3C CSS 绝对长度定义](https://www.w3.org/TR/css-values-4/#absolute-lengths)
- 输入 `1.25rem @ 16px to px` 得到 `20px`，输入 `20px @ 16px to rem` 得到 `1.25rem`。在 `@` 后填写根元素的正字号，使用 `px`。结果可直接粘贴为 CSS 长度。 [W3C CSS 相对字号单位](https://www.w3.org/TR/css-values-4/#font-relative-lengths)
- 输入 `1.5em @ 18px to px` 得到 `27px`。也可换算 `lh` 和 `rlh`，例如 `48px @ 24px to lh` 得到 `2lh`。在 `@` 后用 `px` 填写相应的字号或行高，`rlh` 使用根元素行高。 [W3C CSS 相对字号和行高单位](https://www.w3.org/TR/css-values-4/#font-relative-lengths)
- 输入 `2.5vw @ 1440×900 to px` 得到 `36px`，输入 `36px @ 1440×900 to vw` 得到 `2.5vw`。也可换算 `vh`、`vmin` 或 `vmax`，在 `@` 后填写视口以像素计的正整数宽和高。 [W3C CSS 视口单位](https://www.w3.org/TR/css-values-4/#viewport-relative-lengths)
- 输入 `宽高比: 1920×1080` 得到 `16:9`。加上 `按宽2560` 可按原宽高比得到 `2560 × 1440`，也可用 `按高720` 指定高度。另一边四舍五入到整数像素。
- 输入 `像素密度: 3840×2160 @ 27 in` 得到 `163.18 PPI · 59.77 × 33.62 cm`。尺寸指屏幕对角线，按正方形像素算出屏幕宽和高。也可使用 `按 27英寸` 或输入厘米尺寸。
- 输入 `比例尺: 1:50000 3.2 cm to km`，可把图上的长度换成实际距离 `1.6 km`。用 `比例尺: 图上 1:50000 1.6 km to cm` 可反向换算。已知两段距离时，输入 `比例尺: 求 3.2 cm = 1.6 km` 得到 `1:50000`。 [美国地质调查局的比例尺说明](https://www.usgs.gov/educational-resources/finding-your-way-map-and-compass)
- 输入 `纸张: B5` 得到 `176 × 250 mm`，输入 `纸张: A4 @ 300 dpi` 得到 `2480 × 3508 px`。用 `纸张: A4 to A5` 可算出能放入目标纸张的等比缩放比例 `70.47%`，结果向下保留两位小数。纸型默认纵向，可加 `横向`。 [ISO 216 尺寸表](https://preview.sist.si/sist-preview/36631/c0883203ea25445c9992bb09343620c5/ISO-216-2007.pdf) [Letter 与 Legal 尺寸](https://www.ncbi.nlm.nih.gov/IEB/ToolBox/CPP_DOC/doxyhtml/print__media_8hpp_source.html#l00084)
- 输入 `纸张: 出血 A4 @ 3 mm` 可在四边各加 3 毫米，得到 `216 × 303 mm`。继续加 `@ 300 dpi` 可换算成 `2551 × 3579 px`，像素尺寸取最接近的整数。出血量可填零、小数或算式，纸型可加 `横向`。 [Adobe 出血区域说明](https://helpx.adobe.com/indesign/desktop/print/page-set-up-and-printer-marks/print-bleed-and-slug-areas.html)
- 输入 `区域: -1920, 50 @ 100×200` 可生成 `-1920, 50, -1820, 250`，可直接粘贴到鼠标位置条件的「自定义范围」。输入四个坐标可查看宽高和中心，加 `移动 50, -10` 可按偏移平移，用 `交集` 可求两个矩形的重叠范围。坐标以物理像素计，范围为 `[左, 右) × [上, 下)`。

## 颜色与对比度

- 输入 `颜色: #3A86FF` 可预览颜色并得到 `rgb(58, 134, 255)`，输入 `颜色: rgba(58, 134, 255, 0.5)` 可转回 HEX，结果带透明度时保留其通道。
- 输入 `颜色: hsl(210 100% 50%)` 得到 `#0080FF`，也可以输入带透明度的 HSL 颜色。
- 输入 `颜色: rebeccapurple` 得到 `#663399`。固定的 CSS 颜色名也可用于叠加和对比度查询，`transparent` 可用于带透明度的换算和叠加。参见 [CSS Color 4 的颜色名](https://www.w3.org/TR/css-color-4/#named-colors)。
- 输入 `颜色: #FF800080 to hsl` 得到 `hsl(30.118 100% 50% / 0.502)`。用 `to hex`、`to rgb` 或 `to hsl` 可指定输出格式。
- 输入 `颜色: hwb(210 10% 20%)` 得到 `#1A73CC`，也可用 `to hwb` 输出色相、白度和黑度。白度和黑度各可输入 0 至 100 的数值或百分数。参见 [CSS Color 4 的 HWB 语法](https://www.w3.org/TR/css-color-4/#the-hwb-notation)。
- 输入 `颜色: oklch(70% 25% 180 / 50%)` 得到带透明度的 `#4BB3A180`。用 `颜色: #f00 to oklch` 可反向换算。OKLCH 色度的 `100%` 对应 `0.4`，超出 sRGB 色域时会显示提示。 [CSS Color 4 的 OKLCH 语法](https://www.w3.org/TR/css-color-4/#the-oklch-notation)
- 输入 `颜色: #f00 to oklab` 得到 `oklab(0.627955 0.224863 0.125846)`。也可输入 OKLab 色值换算为 HEX，支持带符号的 a、b 分量和透明度，a、b 的 `100%` 对应 `0.4`。超出 sRGB 色域时会显示提示。 [CSS Color 4 的 OKLab 语法](https://www.w3.org/TR/css-color-4/#the-oklab-notation)
- 输入 `对比度: #fff vs #000` 会预览两个不透明颜色，并显示 `21:1`。计算采用 [WCAG 2.2 的对比度定义](https://www.w3.org/TR/WCAG22/#dfn-contrast-ratio)。
- 输入 `颜色: 色差 red vs lime` 可比较两个不透明 sRGB 颜色，显示两个色样和约 `0.5198` 的 ΔEOK。计算使用两色在 OKLab 空间中的欧氏距离，相同色值的结果为 0。 [CSS Color 4 的 ΔEOK 公式](https://www.w3.org/TR/css-color-4/#color-difference)
- 输入 `颜色: #0080FF80 叠加 #fff` 得到 `#7FBFFF`。前一种颜色覆盖在后一种颜色上，也可用 `over`，按 sRGB 通道计算 [透明度叠加](https://www.w3.org/TR/compositing-1/#simplealphacompositing)。
- 对比度和色差的任一侧也可先叠加到底色。例如 `对比度: #0008 叠加 #fff vs #fff` 会预览合成后的 `#777777` 与白色，得到约 `4.478:1`。两侧合成后的颜色须为不透明。 [WCAG 2.2 的对比度定义](https://www.w3.org/TR/WCAG22/#dfn-contrast-ratio)
- 输入 `颜色: color-mix(in srgb, #fff 25%, #000)` 得到 `#404040`。搜索框按 8 位 sRGB 通道混合两个颜色，支持在色值前后指定百分比。两个比例都省略时各占 50%，都指定且总和低于 100% 时会保留相应的透明度。 [CSS Color 5 的颜色混合](https://www.w3.org/TR/css-color-5/#color-mix)
- 输入 `颜色: color-mix(in srgb-linear, white, black)` 得到 `#BCBCBC`。该模式先将 sRGB 通道转为线性光强，按权重与透明度混合，再转回 sRGB。 [CSS Color 5 的颜色混合](https://www.w3.org/TR/css-color-5/#color-mix)
- 输入 `颜色: color-mix(in oklab, #000, #fff)` 得到 `#636363`。可用 `颜色: OKLab色阶 #000 到 #fff @ 3` 在同一空间等间隔取色。混合色超出 sRGB 色域时，搜索框会提示。 [CSS Color 5 的颜色混合](https://www.w3.org/TR/css-color-5/#color-mix)
- 显示单个色样时按 `Tab`，可将该颜色以 HEX 填回输入框，并保留透明度。接着可以输入 `to hsl` 换格式，或输入 `叠加 #fff` 合成到白色背景。
- 输入 `颜色: 色阶 #004080 到 #80C0FF @ 5`，可生成包含起止色的 5 个 HEX 色值。数量可填 2 至 32，按 sRGB 等间隔插值，半透明颜色使用预乘透明度插值。 [CSS Color 5 的颜色混合](https://www.w3.org/TR/css-color-5/#color-mix)
- 输入 `颜色: 线性色阶 #000 到 #fff @ 3`，会按线性光强等间距取色，再转回 sRGB HEX。黑白之间的中间色为 `#BCBCBC`，半透明颜色也支持。 [CSS Color 5 的颜色混合](https://www.w3.org/TR/css-color-5/#color-mix)
- 输入 `颜色: 文字色 #3A86FF` 得到 `#000000` 和色样。搜索框比较黑字、白字在指定不透明底色上的对比度，返回对比度更高的颜色。半透明颜色可在同一条输入里用 `叠加` 合成底色。 [WCAG 2.2 的对比度定义](https://www.w3.org/TR/WCAG22/#dfn-contrast-ratio)
