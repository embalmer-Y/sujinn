package com.sujinn.app

import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException

class MainActivity : ComponentActivity() {
    private val mainHandler = Handler(Looper.getMainLooper())
    private var status by mutableStateOf("就绪")
    private var output by mutableStateOf("")
    private var running by mutableStateOf(false)

    @Volatile
    private var holdProcess: Process? = null

    @Volatile
    private var stoppingHold = false

    @Volatile
    private var engineProcess: Process? = null

    @Volatile
    private var stoppingEngine = false

    private var taskGoal by mutableStateOf("在任务工作区创建 done.txt")
    private var taskPhase by mutableStateOf("未运行")
    private var taskDetail by mutableStateOf("")
    private var taskResult by mutableStateOf("")
    private var taskDeliverable by mutableStateOf("")
    private var taskCanAccept by mutableStateOf(false)
    private var taskBusy by mutableStateOf(false)
    private var taskId by mutableStateOf<String?>(null)
    private var subtaskId by mutableStateOf<String?>(null)
    private var approvalId by mutableStateOf<String?>(null)
    private var taskCanApprove by mutableStateOf(false)
    private var autoAcceptAfterReview = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Log.i(TAG, "onCreate extras=${intent?.extras}")
        setContent {
            // Debug automation hook, used by adb-driven smoke tests:
            //   am start -n com.sujinn.app/.MainActivity --ez autorun_hello true
            //   am start -n com.sujinn.app/.MainActivity --ez autorun_hold true
            LaunchedEffect(Unit) {
                Log.i(TAG, "autorun effect")
                if (intent?.getBooleanExtra("autorun_hello", false) == true) {
                    runHello()
                }
                if (intent?.getBooleanExtra("autorun_hold", false) == true) {
                    startHold()
                    mainHandler.postDelayed({ stopHold() }, 4000)
                }
                if (intent?.getBooleanExtra("autorun_engine", false) == true) {
                    startEngine()
                }
                if (intent?.getBooleanExtra("autorun_task", false) == true) {
                    autoAcceptAfterReview =
                        intent?.getBooleanExtra("autorun_task_accept", false) == true
                    mainHandler.postDelayed({ runExampleTask() }, 2500)
                }
            }
            MaterialTheme {
                Surface(
                    modifier = Modifier
                        .fillMaxSize()
                        .safeDrawingPadding(),
                ) {
                    Column(
                        modifier = Modifier
                            .padding(16.dp)
                            .verticalScroll(rememberScrollState()),
                    ) {
                        Text(
                            "Sujinn R1 · tawcroot",
                            style = MaterialTheme.typography.headlineSmall,
                        )
                        Spacer(Modifier.height(8.dp))
                        Text("状态: $status")
                        Spacer(Modifier.height(12.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Button(onClick = ::runHello, enabled = !running) {
                                Text("运行 guest hello")
                            }
                            Button(onClick = ::startHold, enabled = !running) {
                                Text("启动常驻 guest")
                            }
                        }
                        Spacer(Modifier.height(8.dp))
                        Button(
                            onClick = ::stopHold,
                            enabled = running && holdProcess != null,
                        ) {
                            Text("停止 guest")
                        }
                        Spacer(Modifier.height(8.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Button(onClick = ::startEngine, enabled = !running) {
                                Text("启动 engine")
                            }
                            Button(
                                onClick = ::stopEngine,
                                enabled = engineProcess != null,
                            ) {
                                Text("停止 engine")
                            }
                        }
                        Spacer(Modifier.height(16.dp))
                        Text("任务面板", style = MaterialTheme.typography.titleMedium)
                        Spacer(Modifier.height(4.dp))
                        OutlinedTextField(
                            value = taskGoal,
                            onValueChange = { taskGoal = it },
                            label = { Text("任务目标") },
                            modifier = Modifier.fillMaxWidth(),
                        )
                        Spacer(Modifier.height(8.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Button(onClick = ::runExampleTask, enabled = !taskBusy) {
                                Text("运行示例任务")
                            }
                            Button(
                                onClick = ::approvePlan,
                                enabled = !taskBusy && taskCanApprove,
                            ) {
                                Text("批准计划")
                            }
                            Button(
                                onClick = ::acceptTask,
                                enabled = !taskBusy && taskCanAccept,
                            ) {
                                Text("验收交付")
                            }
                        }
                        Spacer(Modifier.height(8.dp))
                        Text("任务状态: $taskPhase")
                        if (taskDetail.isNotEmpty()) {
                            Text(taskDetail, fontFamily = FontFamily.Monospace)
                        }
                        if (taskResult.isNotEmpty()) {
                            Text("结果:", style = MaterialTheme.typography.titleSmall)
                            SelectionContainer {
                                Text(taskResult, fontFamily = FontFamily.Monospace)
                            }
                        }
                        if (taskDeliverable.isNotEmpty()) {
                            Text("交付物:", style = MaterialTheme.typography.titleSmall)
                            SelectionContainer {
                                Text(taskDeliverable, fontFamily = FontFamily.Monospace)
                            }
                        }
                        Spacer(Modifier.height(12.dp))
                        Text("输出:", style = MaterialTheme.typography.titleMedium)
                        Spacer(Modifier.height(4.dp))
                        SelectionContainer {
                            Text(
                                output.ifEmpty { "（无）" },
                                fontFamily = FontFamily.Monospace,
                            )
                        }
                    }
                }
            }
        }
    }

    private fun runHello() {
        running = true
        status = "启动 guest hello..."
        output = ""
        Thread {
            try {
                val result = GuestSmoke.runHello(applicationContext)
                Log.i(TAG, "guest hello result: $result")
                mainHandler.post {
                    status = "guest hello 已结束"
                    output = result
                    running = false
                }
            } catch (e: Throwable) {
                Log.e(TAG, "guest hello failed", e)
                mainHandler.post {
                    status = "启动失败"
                    output = e.toString()
                    running = false
                }
            }
        }.start()
    }

    private fun startHold() {
        running = true
        stoppingHold = false
        status = "启动常驻 guest..."
        output = ""
        Thread {
            try {
                val p = GuestSmoke.startHold(applicationContext)
                holdProcess = p
                val reader = p.inputStream.bufferedReader()
                var rest = ""
                try {
                    val first = reader.readLine()
                    Log.i(TAG, "guest hold started: $first")
                    mainHandler.post {
                        status = "guest 运行中"
                        output = first ?: ""
                    }
                    rest = reader.readText()
                } catch (e: IOException) {
                    // destroy() closes the pipe and interrupts the reader;
                    // that is the normal path when the user presses stop.
                    if (!stoppingHold) throw e
                }
                val code = p.waitFor()
                holdProcess = null
                Log.i(TAG, "guest hold exited: $code")
                mainHandler.post {
                    status = "guest 已退出"
                    output = (output + "\nexit=$code\n$rest").trim()
                    running = false
                }
            } catch (e: Throwable) {
                holdProcess = null
                Log.e(TAG, "guest hold failed", e)
                mainHandler.post {
                    status = "启动失败"
                    output = e.toString()
                    running = false
                }
            }
        }.start()
    }

    private fun stopHold() {
        val p = holdProcess ?: return
        stoppingHold = true
        Log.i(TAG, "guest hold stop requested")
        status = "停止 guest..."
        p.destroy()
    }

    private fun startEngine() {
        running = true
        stoppingEngine = false
        status = "启动 engine..."
        output = ""
        Thread {
            try {
                val p = GuestSmoke.startEngine(applicationContext)
                engineProcess = p
                val reader = p.inputStream.bufferedReader()
                var ready = false
                try {
                    while (true) {
                        val line = reader.readLine() ?: break
                        Log.i(TAG, "engine: $line")
                        if (!ready && line.contains("\"event\":\"sujinnd_ready\"")) {
                            ready = true
                            mainHandler.post {
                                status = "engine 就绪"
                                output = line
                            }
                        }
                    }
                } catch (e: IOException) {
                    if (!stoppingEngine) throw e
                }
                val code = p.waitFor()
                engineProcess = null
                Log.i(TAG, "engine exited: $code")
                mainHandler.post {
                    status = "engine 已退出"
                    running = false
                }
            } catch (e: Throwable) {
                engineProcess = null
                Log.e(TAG, "engine failed", e)
                mainHandler.post {
                    status = "engine 启动失败"
                    output = e.toString()
                    running = false
                }
            }
        }.start()
    }

    private fun stopEngine() {
        val p = engineProcess ?: return
        stoppingEngine = true
        Log.i(TAG, "engine stop requested")
        status = "停止 engine..."
        p.destroy()
    }

    private fun engineMetadata(): JSONObject {
        val file = File(
            applicationContext.filesDir,
            "rootfs-ubuntu/var/lib/sujinn/run/sujinnd.json",
        )
        return JSONObject(file.readText())
    }

    private fun runExampleTask() {
        if (taskBusy) return
        taskBusy = true
        taskCanAccept = false
        taskCanApprove = false
        approvalId = null
        taskPhase = "连接 engine..."
        taskDetail = ""
        taskResult = ""
        taskDeliverable = ""
        val goal = taskGoal.trim().ifEmpty { "在任务工作区创建 done.txt" }
        Thread {
            var client: EngineClient? = null
            try {
                val metadata = engineMetadata()
                client = EngineClient(
                    metadata.getInt("port"),
                    metadata.getString("auth_token"),
                )
                client.connect()
                client.request(
                    "settings.set",
                    JSONObject().put("key", "approval.policy").put("value", "plan"),
                    idempotent = true,
                )
                val bot = client.request(
                    "bots.create",
                    JSONObject()
                        .put("name", "AndroidWorker-${System.currentTimeMillis()}")
                        .put("role", "文件任务 Worker")
                        .put(
                            "prompt",
                            "使用会话提供的固定工具完成文件任务；不得使用任意 shell。",
                        )
                        .put("backend", "dsh")
                        .put("permission", "write"),
                    idempotent = true,
                ).getJSONObject("bot")
                val created = client.request(
                    "tasks.create",
                    JSONObject()
                        .put("title", "手机任务示例")
                        .put("goal", goal)
                        .put(
                            "spec",
                            "使用固定工具在任务工作区写入 done.txt；不得使用任意 shell。",
                        )
                        .put("cwd", "/var/lib/sujinn/workspace")
                        .put("complexity", "simple")
                        .put(
                            "subtasks",
                            JSONArray().put(
                                JSONObject()
                                    .put("title", "写入 done.txt")
                                    .put("description", "使用固定工具 file_write 创建 done.txt")
                                    .put(
                                        "acceptance",
                                        "done.txt 存在，内容为 done by sujinn fixed tool",
                                    )
                                    .put("bot_id", bot.getString("id"))
                                    .put("kind", "write"),
                            ),
                        ),
                    idempotent = true,
                )
                val currentTaskId = created.getJSONObject("task").getString("id")
                val currentSubtaskId = created.getJSONArray("subtasks").getJSONObject(0)
                    .getString("id")
                taskId = currentTaskId
                subtaskId = currentSubtaskId
                Log.i(TAG, "task created: $currentTaskId")
                val approval = created.optJSONObject("approval")
                if (approval != null) {
                    approvalId = approval.getString("id")
                    Log.i(TAG, "plan approval created: $approvalId")
                    mainHandler.post {
                        taskCanApprove = true
                        taskPhase = "等待审批计划"
                        taskDetail = "审批: ${approval.optString("title")}\n目标: $goal\n批准后 Worker 才会开始执行。"
                        taskBusy = false
                        if (autoAcceptAfterReview) {
                            mainHandler.postDelayed({ approvePlan() }, 250)
                        }
                    }
                } else {
                    var awaitingReview = false
                    for (i in 1..120) {
                        val detail = client.request(
                            "tasks.get",
                            JSONObject().put("task_id", currentTaskId),
                        )
                        val taskStatus = detail.getJSONObject("task").getString("status")
                        val sub = detail.getJSONArray("subtasks").getJSONObject(0)
                        val subStatus = sub.getString("status")
                        val result = sub.optString("result")
                        val error = sub.optString("last_error")
                        mainHandler.post {
                            taskPhase = "任务 $taskStatus / 子任务 $subStatus"
                            taskDetail = buildString {
                                append("目标: $goal\n")
                                append("验收: 工作区存在 done.txt\n")
                                if (result.isNotEmpty()) append("Worker 结果: $result\n")
                                if (error.isNotEmpty()) append("错误: $error\n")
                            }
                            taskResult = result
                        }
                        if (subStatus == "awaiting_review") {
                            awaitingReview = true
                            break
                        }
                        if (taskStatus in setOf("done", "failed", "cancelled", "interrupted", "paused") ||
                            subStatus in setOf("failed", "cancelled", "interrupted")
                        ) {
                            break
                        }
                        Thread.sleep(1000)
                    }
                    mainHandler.post {
                        taskCanAccept = awaitingReview
                        taskBusy = false
                        if (awaitingReview && autoAcceptAfterReview) {
                            autoAcceptAfterReview = false
                            mainHandler.postDelayed({ acceptTask() }, 250)
                        }
                    }
                }
            } catch (e: Throwable) {
                Log.e(TAG, "task flow failed", e)
                mainHandler.post {
                    taskPhase = "任务失败"
                    taskDetail = e.toString()
                    taskBusy = false
                }
            } finally {
                client?.close()
            }
        }.start()
    }

    private fun approvePlan() {
        val currentApprovalId = approvalId ?: return
        val currentTaskId = taskId ?: return
        if (taskBusy) return
        taskBusy = true
        taskCanApprove = false
        taskPhase = "批准计划中..."
        Thread {
            var client: EngineClient? = null
            try {
                val metadata = engineMetadata()
                client = EngineClient(
                    metadata.getInt("port"),
                    metadata.getString("auth_token"),
                )
                client.connect()
                client.request(
                    "approvals.resolve",
                    JSONObject()
                        .put("approval_id", currentApprovalId)
                        .put("approved", true),
                    idempotent = true,
                )
                Log.i(TAG, "plan approved: $currentApprovalId")
                var awaitingReview = false
                for (i in 1..120) {
                    val detail = client.request(
                        "tasks.get",
                        JSONObject().put("task_id", currentTaskId),
                    )
                    val taskStatus = detail.getJSONObject("task").getString("status")
                    val sub = detail.getJSONArray("subtasks").getJSONObject(0)
                    val subStatus = sub.getString("status")
                    val result = sub.optString("result")
                    val error = sub.optString("last_error")
                    mainHandler.post {
                        taskPhase = "任务 $taskStatus / 子任务 $subStatus"
                        taskDetail = buildString {
                            append("计划已批准\n")
                            append("验收: 工作区存在 done.txt\n")
                            if (result.isNotEmpty()) append("Worker 结果: $result\n")
                            if (error.isNotEmpty()) append("错误: $error\n")
                        }
                        taskResult = result
                    }
                    if (subStatus == "awaiting_review") {
                        awaitingReview = true
                        break
                    }
                    if (taskStatus in setOf("done", "failed", "cancelled", "interrupted", "paused") ||
                        subStatus in setOf("failed", "cancelled", "interrupted")
                    ) {
                        break
                    }
                    Thread.sleep(1000)
                }
                mainHandler.post {
                    taskCanAccept = awaitingReview
                    taskBusy = false
                    if (awaitingReview && autoAcceptAfterReview) {
                        autoAcceptAfterReview = false
                        mainHandler.postDelayed({ acceptTask() }, 250)
                    }
                }
            } catch (e: Throwable) {
                Log.e(TAG, "approve plan failed", e)
                mainHandler.post {
                    taskPhase = "审批失败"
                    taskDetail = e.toString()
                    taskBusy = false
                }
            } finally {
                client?.close()
            }
        }.start()
    }

    private fun acceptTask() {
        val currentSubtaskId = subtaskId ?: return
        val currentTaskId = taskId ?: return
        if (taskBusy) return
        taskBusy = true
        taskPhase = "验收中..."
        Thread {
            var client: EngineClient? = null
            try {
                val metadata = engineMetadata()
                client = EngineClient(
                    metadata.getInt("port"),
                    metadata.getString("auth_token"),
                )
                client.connect()
                client.request(
                    "subtasks.accept",
                    JSONObject().put("subtask_id", currentSubtaskId),
                    idempotent = true,
                )
                for (i in 1..30) {
                    val detail = client.request(
                        "tasks.get",
                        JSONObject().put("task_id", currentTaskId),
                    )
                    val status = detail.getJSONObject("task").getString("status")
                    val subStatus = detail.getJSONArray("subtasks").getJSONObject(0)
                        .getString("status")
                    mainHandler.post {
                        taskPhase = "任务 $status / 子任务 $subStatus"
                    }
                    if (status != "active") break
                    Thread.sleep(500)
                }
                val file = File(
                    applicationContext.filesDir,
                    "rootfs-ubuntu/var/lib/sujinn/workspace/done.txt",
                )
                val content = if (file.exists()) file.readText() else "（done.txt 不存在）"
                Log.i(TAG, "deliverable: $content")
                mainHandler.post {
                    taskDeliverable = content
                    taskResult = "已验收；任务完成后显示交付物"
                    taskCanAccept = false
                    taskBusy = false
                }
            } catch (e: Throwable) {
                Log.e(TAG, "accept failed", e)
                mainHandler.post {
                    taskPhase = "验收失败"
                    taskDetail = e.toString()
                    taskBusy = false
                }
            } finally {
                client?.close()
            }
        }.start()
    }

    companion object {
        private const val TAG = "SujinnSmoke"
    }
}
