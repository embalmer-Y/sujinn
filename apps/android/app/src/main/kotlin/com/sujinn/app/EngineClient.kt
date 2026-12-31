@file:Suppress("PARAMETER_NAME_CHANGED_ON_OVERRIDE")

package com.sujinn.app

import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject
import java.util.UUID
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong

/**
 * Minimal WebSocket JSON-RPC client for the R1 engine task panel.
 *
 * The runtime token stays in memory and is never logged. This is a local-only
 * development surface; the production App will move token minting to a native
 * token proxy and Keystore.
 */
class EngineClient(
    port: Int,
    private val token: String,
) {
    private val client = OkHttpClient.Builder()
        .readTimeout(0, TimeUnit.MILLISECONDS)
        .build()
    private val socketRequest = Request.Builder()
        .url("ws://127.0.0.1:$port/rpc")
        .build()
    private val pending = ConcurrentHashMap<Long, CompletableFuture<JSONObject>>()
    private val nextId = AtomicLong(1)
    private val connected = CompletableFuture<Unit>()
    private var socket: WebSocket? = null

    fun connect() {
        socket = client.newWebSocket(
            socketRequest,
            object : WebSocketListener() {
                override fun onOpen(webSocket: WebSocket, response: Response) {
                    val hello = JSONObject()
                        .put("t", "hello")
                        .put("protocol", 1)
                        .put("min_server", 1)
                        .put("token", token)
                        .put(
                            "client",
                            JSONObject()
                                .put("name", "sujinn-android")
                                .put("version", "0.5.0"),
                        )
                        .put("capabilities", org.json.JSONArray(listOf("chat", "events.resume")))
                    webSocket.send(hello.toString())
                }

                override fun onMessage(webSocket: WebSocket, t: String) {
                    val message = runCatching { JSONObject(t) }.getOrNull() ?: return
                    when (message.optString("t")) {
                        "hello.ok" -> connected.complete(Unit)
                        "res" -> {
                            val id = message.optLong("id")
                            pending.remove(id)?.complete(message)
                        }
                        "ping" -> webSocket.send(
                            JSONObject()
                                .put("t", "pong")
                                .put("ts", message.optLong("ts"))
                                .toString(),
                        )
                        "resync" -> {}
                    }
                }

                override fun onFailure(
                    webSocket: WebSocket,
                    failure: Throwable,
                    response: Response?,
                ) {
                    val error = failure.message ?: failure.toString()
                    connected.completeExceptionally(IllegalStateException(error))
                    pending.values.forEach {
                        it.completeExceptionally(IllegalStateException(error))
                    }
                    pending.clear()
                }

                override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                    connected.completeExceptionally(IllegalStateException("connection closed"))
                    pending.values.forEach {
                        it.completeExceptionally(IllegalStateException("connection closed"))
                    }
                    pending.clear()
                }
            },
        )
        connected.get(10, TimeUnit.SECONDS)
    }

    fun request(method: String, params: JSONObject, idempotent: Boolean = false): JSONObject {
        val id = nextId.getAndIncrement()
        val frame = JSONObject()
            .put("t", "req")
            .put("id", id)
            .put("m", method)
            .put("p", params)
        if (idempotent) {
            frame.put("idem", UUID.randomUUID().toString())
        }
        val future = CompletableFuture<JSONObject>()
        pending[id] = future
        val webSocket = socket ?: throw IllegalStateException("not connected")
        if (!webSocket.send(frame.toString())) {
            pending.remove(id)
            throw IllegalStateException("websocket send failed")
        }
        val response = future.get(30, TimeUnit.SECONDS)
        if (!response.optBoolean("ok")) {
            throw IllegalStateException(
                "RPC $method failed: ${response.optJSONObject("e")?.optString("message") ?: response}",
            )
        }
        return response.optJSONObject("r") ?: JSONObject()
    }

    fun close() {
        socket?.close(1000, "client done")
        client.dispatcher.executorService.shutdown()
        client.connectionPool.evictAll()
    }
}
