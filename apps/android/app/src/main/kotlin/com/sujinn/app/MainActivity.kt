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
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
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
            }
            MaterialTheme {
                Surface(modifier = Modifier.fillMaxSize()) {
                    Column(modifier = Modifier.padding(16.dp)) {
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

    companion object {
        private const val TAG = "SujinnSmoke"
    }
}
