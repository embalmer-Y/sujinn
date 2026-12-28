# sujinn R0 评测集

- `suites/r0-main.json`：40 个主任务（文件转换、表格整理、票据归档、资料调研、定时摘要/跟进各 8 个）+ 8 个边界任务；K=8、四臂，共 1536 次计划运行。
- `fixtures/<task-id>/`：合成夹具，不含真实客户数据。
- `acceptance/`：独立 Python 验收器；输入 JSON，输出 `{accepted, success_basis, failure_class, checks}`。
- `build_r0.py`：重建夹具和 `r0-main.json` 的生成脚本。

预算在 `build_r0.py` 中按任务族暂定，尚未按真实模型价格和首轮运行校准；在正式实验前必须冻结预算、模型、价格表、工具和 harness 版本，并记录到报告里。

本地自检（不调用模型）：

```bash
python3 eval/build_r0.py
python3 eval/test_acceptance.py
cargo run -p sujinn-eval -- validate eval/suites/r0-main.json
```

任务集需要与经验集/测试实例隔离；当前所有夹具都是测试用合成数据。
