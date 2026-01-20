我在 /home/zier/code/review/pd 目录下运行 /home/zier/code/pr-lens/target/debug/prlens https://git.pingcap.net/pingkai/pd/pulls/44, 输出如下：
```
2026-01-20T02:51:02.899447Z  INFO 输出目录：./prlens-out/pr-44-pingkai-pd-20260120-025102
2026-01-20T02:51:02.899983Z  INFO 拉取 PR 元信息...
2026-01-20T02:51:03.155427Z  INFO 拉取 PR 文件列表...
2026-01-20T02:51:03.337763Z  INFO 拉取 PR patch/diff...
2026-01-20T02:51:03.708809Z  INFO 调用本地 codex 生成 review_opinions...
2026-01-20T03:00:34.085366Z  INFO 调用本地 codex 生成 review_guide...
2026-01-20T03:11:24.251731Z  WARN review_opinions 未生成成功，将导出失败占位内容
2026-01-20T03:11:24.253500Z  WARN review_guide 未生成成功，将导出失败占位内容
导出完成：
- ./prlens-out/pr-44-pingkai-pd-20260120-025102/review_opinions.md
- ./prlens-out/pr-44-pingkai-pd-20260120-025102/review_guide.md
- ./prlens-out/pr-44-pingkai-pd-20260120-025102/context.md
```

这个文件加中有输出的结果：/home/zier/code/review/pd/prlens-out/pr-44-pingkai-pd-20260120-025102

这里面我发现了两个问题：
1、在调用 codex 的时候，应该把 codex 的输出重定向到日志输出，否则用户在前台看不到 codex 的工作进展，会卡很久，体验不好
2、看日志思路是 git apply 错误了，检查一下是不是 pr 所在的分支和本地代码目录所在的 codebase 不一样，从而无法 apply，应该使用 git worktree 在不污染当前代码的前提下，切换到 pr 所在的 codebase，再进行 apply。

重要指示：
- 你有无限的上下文额度，请详细阅读所有你还不清楚的代码，不要靠名字猜，彻底消除所有疑问，直到你完全掌握全貌后再开始编写代码
- 保持整体简洁、简单、不要引入过度复杂的抽象
- 我们的项目是 infra 层项目，因此一定要保证高性能，尽可能减少 Hot Path 上的内存分配、内存复制
- 你的代码应当具有面向生产环境的质量
- 你应当首先检查这份设计文档，结合代码现状，确认设计的可行性。如果你发现设计中有不合理或无法实现的地方，请指出并给出改进建议
- 你应当实现设计中提到的所有关键部分，确保系统能够按照设计文档的思路工作
- 你应当编写必要的单元测试并测试通过，测试应当追求简洁且覆盖关键逻辑
- 你应当分模块逐一实现、测试，确保每个模块都符合预期后再进行下一个模块的实现，每个模块做到职责单一、清晰，而不要几个模块混在一起实现和测试
  这个文档没有明确独立列出具体需要哪些模块，以及它们的接口应该长成什么样子，你需要根据设计文档、结合代码的理解、自行拆解模块并定义接口
- 对于 public API 需要编写必要的 Doc Comment，对于比较 tricky 的实现细节需要编写注释、确保代码可读性
