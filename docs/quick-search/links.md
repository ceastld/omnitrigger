# 网址与路径

[快速搜索](README.md) · 在主窗口按 `Ctrl+K` 打开，按 `F1` 查看当前命令的示例。

用 `URL:` 处理网址，用 `路径:` 拆分或拼接 Windows 路径。查找本机文件见[文件搜索与预览](files.md)。

[编码与参数](#编码与参数) · [拆解与清理](#拆解与清理) · [拼接与改写](#拼接与改写) · [本地路径](#本地路径)

## 编码与参数

- 输入 `URL: 编码 北京 A+B` 可把文本转换为 URL 参数值，得到 `%E5%8C%97%E4%BA%AC%20A%2BB`。用 `URL: 解码` 加上编码后的值即可还原文本，解码保留原样写入的加号。
- 输入 `URL: 表单编码 北京 A+B` 得到 `%E5%8C%97%E4%BA%AC+A%2BB`。用 `URL: 表单解码` 还原时，`+` 表示空格，`%2B` 表示加号。 [WHATWG 表单编码规则](https://url.spec.whatwg.org/#concept-urlencoded-serializer)
- 输入 `URL: 参数 https://example.invalid/?tag=a+1&tag=b%2Bc` 可逐行查看解码后的名称和值。也可粘贴查询串，结果按原有顺序保留重名参数。 [WHATWG 查询参数解析规则](https://url.spec.whatwg.org/#concept-urlencoded-parser)
- 用 `URL: 参数JSON` 可把查询参数转成 `[["tag","a 1"],["tag","b+c"]]` 这样的名称和值数组。用 `URL: 生成查询串` 加上数组，可按表单编码生成 `tag=a+1&tag=b%2Bc`。两种操作都保留参数顺序和重名项。 [WHATWG 表单编码规则](https://url.spec.whatwg.org/#concept-urlencoded-serializer)
- 用 `URL: 参数CSV` 加上网址或查询串，可预览解码后的名称和值，保留原顺序及重名项。「有等号」列可区分 `flag` 和 `flag=`。用 `Ctrl+F` 可在表格内查找，按回车复制 CSV。
- 用 `URL: 重复参数CSV` 可查找解码后同名的参数。各组按名称首次出现的顺序列出次数、首次位置和按原顺序排列的值。值数组用 `null` 表示无等号的参数，用 `""` 表示带等号的空值。
- 用 `URL: 取参数 "tag"` 加上完整网址或查询串，可得到该名称的全部值，结果为 JSON 数组。名称按解码后内容匹配并区分大小写，空值保留原位置，没有匹配时返回 `[]`。

## 拆解与清理

- 输入 `URL: 拆解 https://example.invalid:8443/a%20b?x=1#part` 可查看协议、主机、有效端口、路径、查询串和片段。HTTP 与 HTTPS 会采用显式端口或协议的默认端口。 [WHATWG URL 组成](https://url.spec.whatwg.org/#concept-url)
- 用 `URL: 组成差异CSV ["原网址","新网址"]` 可并排查看变化的协议、主机、有效端口、路径、查询串和片段。空查询串或空片段仍会参与比较，例如移除末尾的 `?` 会列为删除查询串。
- 用 `URL: 路径分段 https://example.invalid/docs/a%2Fb/` 得到 `["docs","a/b",""]`。用 `URL: 设路径 ["新文档","a/b",""]` 加上网址，可替换路径并保留查询串与片段。末尾的空段保留斜杠，段内的斜杠会编码为 `%2F`。 [Rust URL 路径段](https://docs.rs/url/2.5.8/url/struct.Url.html#method.path_segments)
- 用 `URL: 路径分段CSV` 可逐段查看序号、URL 解析后的编码形式和解码文字。路径末尾的空段也占一行，段内的 `%2F` 解码为同一单元格里的斜杠。
- 输入 `URL: 去查询串 https://example.invalid/doc?source=mail#part` 得到 `https://example.invalid/doc#part`。结果使用 URL 解析后的格式，保留路径和片段。
- 用 `URL: 取锚点` 加上完整 URL，可把 `#` 后的片段解码为文字。用 `URL: 设锚点 "目录 #2" https://example.invalid/doc?q=a` 可设置并编码文字锚点。`URL: 去锚点` 可移除片段并保留查询参数。
- 输入 `URL: 去参数 source https://example.invalid/doc?q=a%20b&source=mail#part` 得到 `https://example.invalid/doc?q=a%20b#part`。同名参数会一起移除，其余参数保留编码和顺序。名称区分大小写，空格可写作 `%20`。 [WHATWG 查询参数解析规则](https://url.spec.whatwg.org/#concept-urlencoded-parser)
- 输入 `URL: 去参数组 ["source","campaign"]` 后加空格和网址，可同时移除指定名称的全部参数。列表填写解码后的名称，可直接写空格或加号。
- 用 `URL: 去UTM https://example.invalid/doc?q=a%20b&utm_source=mail#part` 得到 `https://example.invalid/doc?q=a%20b#part`。按解码后名称的 `utm_` 前缀移除参数，忽略前缀大小写，保留其他参数的写法与顺序以及网址锚点。 [Google Analytics 的 UTM 参数说明](https://support.google.com/analytics/answer/10917952)
- 输入 `URL: 保留参数 ["q","page"] https://example.invalid/doc?source=mail&q=a%20b&page=2&q=a+b#part` 得到 `https://example.invalid/doc?q=a%20b&page=2&q=a+b#part`。列表填写解码后的名称并区分大小写。匹配项保留原有顺序和编码，同名项可以重复。 [WHATWG 查询参数解析规则](https://url.spec.whatwg.org/#concept-urlencoded-parser)
- 用 `URL: 排序参数` 加上网址，可按解码后的名称排列查询参数。名称按 UTF‑16 码元比较，同名项保留原有顺序。各参数的编码和网址片段照原样保留。 [WHATWG 参数排序规则](https://url.spec.whatwg.org/#dom-urlsearchparams-sort)
- 用 `URL: 去重参数` 加上网址，可移除解码后名称和值都相同的重复项，保留首次出现的写法和顺序。`a+b` 与 `a%20b` 解码后相同，同名但值不同的参数会保留。 [WHATWG 查询参数解析规则](https://url.spec.whatwg.org/#concept-urlencoded-parser)
- 用 `URL: 参数差异 ["原网址","新网址"]` 比较解码后的查询参数，按名称和值列出新增和移除项。参数顺序和网址其他部分不参与比较，重复项按出现次数计算。 [WHATWG 查询参数解析规则](https://url.spec.whatwg.org/#concept-urlencoded-parser)
- 用 `URL: 参数差异CSV` 可在表格里查看相同的比较结果。新增或移除的名称、值和次数各有一列，结果可直接复制或作为 `处理:` 的最后一步。

## 拼接与改写

- 输入 `URL: 拼接 ["https://example.invalid/docs/api/","../guide?lang=zh#intro"]` 得到 `https://example.invalid/docs/guide?lang=zh#intro`。基准网址末尾的斜杠决定相对路径从哪个目录解析。 [Rust URL 相对链接解析](https://docs.rs/url/2.5.8/url/struct.Url.html#method.join)
- 输入 `URL: 相对 ["https://example.invalid/docs/api/","https://example.invalid/docs/guide?lang=zh#intro"]` 得到 `../guide?lang=zh#intro`。两个 HTTP(S) 网址须使用相同协议、主机、端口和登录信息，生成的链接可以用原基准网址拼接还原。 [Rust URL 相对链接生成](https://docs.rs/url/2.5.8/url/struct.Url.html#method.make_relative)
- 输入 `URL: 源 https://example.invalid:8443/doc?x=1#part` 得到 `https://example.invalid:8443`。结果由协议、主机和非默认端口组成。 [WHATWG URL 源的定义](https://url.spec.whatwg.org/#concept-url-origin)
- 用 `URL: 主机统计CSV` 或 `URL: 源统计CSV` 加上每行一个 HTTP 或 HTTPS 网址，可按规范化主机或源统计出现次数。结果按次数从多到少排列，空行跳过，格式错误会指出原文行号。
- 用 `URL: 同源 ["https://example.invalid:443/a","https://example.invalid/b"]` 可比较两个网址的规范化协议、主机与端口。示例得到 `同源 · https://example.invalid`，协议、主机或端口不同时会列出两个源。 [WHATWG 同源规则](https://html.spec.whatwg.org/multipage/browsers.html#same-origin)
- 输入 `URL: 加参数 ["tag","茶"] https://example.invalid/doc?tag=first#part` 会在末尾追加一项。用 `URL: 设参数` 会替换第一个同名项并移除其余同名项。其他查询参数保留编码和顺序。 [WHATWG 表单编码规则](https://url.spec.whatwg.org/#concept-urlencoded-serializer)
- 输入 `URL: 设参数组 [["page","2"],["lang","zh"]] https://example.invalid/doc?page=1&q=a%20b&page=3#part` 可同时更新多个不同名称的参数，得到 `https://example.invalid/doc?page=2&q=a%20b&lang=zh#part`。新增项按填写顺序追加。用 `加参数组` 可追加包含同名项的一组参数。每次最多填写 16 项。
- 用 `URL: 改参数名 ["tag","topic"]` 加上网址，可把解码后名称为 `tag` 的所有参数改名为 `topic`。原值的编码、重名项、无等号的参数和片段都会保留。新名称可含中文和空格。
- 输入 `URL: 文件链接 "C:\Docs\a b.txt"` 得到 `file:///C:/Docs/a%20b.txt`。用 `URL: 文件路径` 加上链接可转回 Windows 路径。支持绝对盘符路径和 UNC 路径。 [Rust URL 文件路径转换](https://docs.rs/url/2.5.8/url/struct.Url.html#method.from_file_path)

## 本地路径

- 输入 `路径: 文件名 "C:\工作\发布 包.tar.gz"` 得到 `发布 包.tar.gz`。换用 `主名`、`扩展名` 或 `上一级`，可分别提取 `发布 包.tar`、`gz` 或 `C:\工作`。操作直接解析粘贴的路径文本。 [Rust 路径组件](https://doc.rust-lang.org/std/path/struct.Path.html)
- 用 `路径: 部件CSV ["C:\\工作\\发布 包.tar.gz","README"]` 可一起预览每条路径的上一级、文件名、主名和扩展名。缺少的部件留空，结果按原顺序排列，一次可填 1 至 128 条路径。
- 用 `路径: 逐行部件CSV` 可直接粘贴每行一条的路径并预览同一张表。路径可用双引号包住，反斜杠按原样输入。空行会跳过，也可放在 `处理:` 中。
- 输入 `路径: 换扩展名 ["C:\\工作\\发布 包.tar.gz",".zip"]` 得到 `C:\工作\发布 包.tar.zip`。用空字符串可删除最后一个扩展名，结果是可复制的路径文本。 [Rust 路径扩展名替换](https://doc.rust-lang.org/std/path/struct.Path.html#method.with_extension)
- 输入 `路径: 拼接 ["C:\\工作","报告 集","2026.txt"]` 得到 `C:\工作\报告 集\2026.txt`。数组首项为起始路径，后续各项为相对路径。 [Rust 路径拼接规则](https://doc.rust-lang.org/std/path/struct.PathBuf.html#method.push)
- 输入 `路径: 相对路径 ["C:\\工作\\资料","C:\\工作\\发布\\2026.txt"]` 得到 `..\发布\2026.txt`。数组首项是基准目录，两项须为同一根下的绝对路径，支持普通盘符和 UNC 共享，路径中省略 `..`。搜索框按路径分段比较。 [Rust 路径分段规则](https://doc.rust-lang.org/std/path/struct.Path.html#method.components)
- 可在 `相对路径` 的数组中继续填写目标路径。同一基准目录下各目标的相对路径按输入顺序逐行输出。
- 输入 `路径: 共同路径 ["C:\\工作\\发布\\A.txt","C:\\工作\\草稿\\B.txt"]` 得到 `C:\工作`。输入两条或更多同盘符或同共享根的绝对路径，结果按完整路径分段保留最长公共前缀。 [Rust 路径前缀规则](https://doc.rust-lang.org/std/path/struct.Path.html#method.starts_with)
- 输入 `路径: 规范化 "C:/工作//发布/./临时/../报告 集.txt"` 得到 `C:\工作\发布\报告 集.txt`。搜索框按分段整理分隔符、`.` 和 `..`，输入可用普通盘符或 UNC 共享根下的绝对路径。越过根目录会给出提示。 [Rust 路径分段规则](https://doc.rust-lang.org/std/path/struct.Path.html#method.components)
- 输入 `路径: 合法文件名 CON.报告?.txt` 得到 `_CON.报告_.txt`。此操作生成单个 Windows 文件名，用下划线替换保留字符，为设备保留名加下划线，并去掉末尾的空格与句点。最多支持 255 个 UTF-16 单元。 [Windows 文件命名规则](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file#naming-conventions)
- 用 `路径: 校验文件名 报告集.txt` 可检查名称是否符合常用 Windows 命名规则，并显示长度。遇到保留设备名、保留字符、末尾空格或句点时，会显示相应原因。用引号包住文件名可保留首尾空格。 [Windows 文件命名规则](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file#naming-conventions)
- 输入 `路径: 转文件网址 C:\docs\report 2026.txt` 得到 `file:///C:/docs/report%202026.txt`。用 `路径: 从文件网址` 可转换回绝对路径。两种操作只转换文本，可处理盘符路径和 UNC 路径。 [Rust 文件网址转换规则](https://docs.rs/url/2.5.8/url/struct.Url.html#method.from_file_path)
