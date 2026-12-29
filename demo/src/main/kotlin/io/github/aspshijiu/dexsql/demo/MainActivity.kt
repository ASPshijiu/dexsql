package io.github.aspshijiu.dexsql.demo

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.text.InputType
import android.text.TextUtils
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.WindowInsets
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.EditText
import android.widget.HorizontalScrollView
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.LinearLayout.LayoutParams
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import java.util.concurrent.Executors

@Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
class MainActivity : Activity() {
    private val accent = Color.rgb(111, 226, 194)
    private val muted = Color.rgb(166, 185, 199)
    private val panel = Color.rgb(25, 40, 53)
    private val dark = Color.rgb(16, 25, 34)
    private val worker = Executors.newSingleThreadExecutor()
    private val session by lazy { QuerySession(applicationContext) }
    private val controls = mutableListOf<Button>()
    private lateinit var target: TextView
    private lateinit var reset: Button
    private lateinit var editor: EditText
    private lateinit var status: TextView
    private lateinit var copy: Button
    private lateinit var table: HorizontalScrollView
    private var preview: Preview? = null

    private fun dp(n: Int) = (n * resources.displayMetrics.density + .5f).toInt()
    private fun row() = LinearLayout(this).apply { gravity = Gravity.CENTER_VERTICAL }
    private fun column() = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
    private fun box(color: Int) = GradientDrawable().apply {
        cornerRadius = dp(10).toFloat()
        setColor(color)
    }
    private fun label(value: String, size: Int = 14, color: Int = muted) = TextView(this).apply {
        text = value
        textSize = size.toFloat()
        setTextColor(color)
    }

    private fun button(title: String, primary: Boolean = false, action: () -> Unit) =
        Button(this).apply {
            text = title
            isAllCaps = false
            minWidth = 0
            minimumWidth = 0
            textSize = 14f
            setTextColor(if (primary) dark else accent)
            setPadding(dp(13), 0, dp(13), 0)
            val surface = box(if (primary) accent else panel)
            background = RippleDrawable(ColorStateList.valueOf(0x28ffffff), surface, null)
            setOnClickListener { action() }
            controls.add(this)
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val body = column().apply {
            setPadding(dp(16), dp(14), dp(16), dp(24))
            isFocusableInTouchMode = true
        }
        val page = ScrollView(this).apply {
            addView(body, MATCH_PARENT, WRAP_CONTENT)
            if (Build.VERSION.SDK_INT >= 30) {
                setOnApplyWindowInsetsListener { view, insets ->
                    val safe = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
                    view.setPadding(safe.left, safe.top, safe.right, safe.bottom)
                    insets
                }
            }
        }
        val header = row()
        header.addView(ImageView(this).apply { setImageResource(R.drawable.ic_database) }, dp(36), dp(36))
        header.addView(label("DexSQL", 24, Color.WHITE).apply {
            typeface = Typeface.DEFAULT_BOLD
            setPadding(dp(10), 0, 0, 0)
        }, LayoutParams(0, WRAP_CONTENT, 1f))
        header.addView(button("选择 APK / DEX") { pick() }, WRAP_CONTENT, dp(44))
        body.addView(header)

        val source = row()
        target = label(QuerySession.SELF).apply {
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.MIDDLE
        }
        source.addView(target, LayoutParams(0, WRAP_CONTENT, 1f))
        reset = button("用示例") { execute(emptyList()) }.apply { visibility = View.GONE }
        source.addView(reset, WRAP_CONTENT, dp(36))
        body.addView(source, MATCH_PARENT, dp(48))

        val presets = row()
        for ((name, query) in examples) {
            presets.addView(button(name) {
                editor.setText(query)
                execute()
            }, LayoutParams(WRAP_CONTENT, dp(38)).apply { marginEnd = dp(8) })
        }
        body.addView(HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            addView(presets)
        })
        editor = EditText(this).apply {
            background = box(panel)
            contentDescription = "SQL 编辑器"
            gravity = Gravity.TOP or Gravity.START
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or
                InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            typeface = Typeface.MONOSPACE
            textSize = 13f
            filters = arrayOf(android.text.InputFilter.LengthFilter(64_000))
            setLineSpacing(dp(3).toFloat(), 1f)
            setTextColor(Color.rgb(222, 238, 250))
            hint = "输入 SELECT 查询"
            setPadding(dp(12), dp(12), dp(12), dp(12))
            minLines = 5
            maxLines = 14
            setText(savedInstanceState?.getString("sql") ?: examples.values.first())
        }
        body.addView(editor, LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
            topMargin = dp(12)
            bottomMargin = dp(12)
        })
        val actions = row()
        actions.addView(button("运行 SQL", true) { execute() }, WRAP_CONTENT, dp(44))
        status = label("", 13).apply { gravity = Gravity.CENTER }
        actions.addView(status, LayoutParams(0, WRAP_CONTENT, 1f))
        copy = button("复制结果") {
            val clipboard = getSystemService(ClipboardManager::class.java)
            clipboard.setPrimaryClip(ClipData.newPlainText("DexSQL", preview?.tsv()))
            if (Build.VERSION.SDK_INT < 33) Toast.makeText(this, "已复制", Toast.LENGTH_SHORT).show()
        }
        actions.addView(copy, WRAP_CONTENT, dp(44))
        body.addView(actions)

        table = HorizontalScrollView(this).apply { background = box(panel) }
        body.addView(table, LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { topMargin = dp(16) })
        body.addView(label("只读查询  ·  最多 500 行  ·  横滑查看完整列", 12).apply {
            setPadding(0, dp(12), 0, 0)
        })
        setContentView(page)
        execute()
    }

    private fun pick() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "*/*"
            putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
        }
        startActivityForResult(intent, 1)
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != 1 || resultCode != RESULT_OK || data == null) return
        val clip = data.clipData
        val files = if (clip != null) List(clip.itemCount) { clip.getItemAt(it).uri }
                    else listOfNotNull(data.data)
        if (files.isNotEmpty()) execute(files.distinct())
    }

    private fun execute(uris: List<Uri>? = null) {
        val sql = editor.text.toString()
        getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(editor.windowToken, 0)
        editor.clearFocus()
        editor.isEnabled = false
        controls.forEach { it.isEnabled = false; it.alpha = .55f }
        status.text = if (uris == null) "正在查询…" else "正在读取…"
        table.removeAllViews()
        preview = null
        worker.execute {
            val result = runCatching {
                if (uris != null) session.select(uris)
                session.execute(sql)
            }
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                target.text = session.target
                reset.visibility = if (session.target == QuerySession.SELF) View.GONE else View.VISIBLE
                editor.isEnabled = true
                controls.forEach { it.isEnabled = true; it.alpha = 1f }
                preview = result.getOrNull()
                copy.isEnabled = preview != null
                copy.alpha = if (copy.isEnabled) 1f else .55f
                result.fold(::show) { error ->
                    status.text = "查询失败"
                    table.addView(label(error.message ?: "无法读取文件", 14, Color.rgb(255, 160, 142))
                        .apply { setPadding(dp(12), dp(12), dp(12), dp(12)) })
                }
                table.scrollTo(0, 0)
            }
        }
    }

    private fun show(data: Preview) {
        status.text = data.status
        val grid = row().apply { gravity = Gravity.TOP }
        fun cell(text: String, color: Int) = label(text, 13, color).apply {
            typeface = Typeface.MONOSPACE
            // Columns are laid out independently. Fallback glyphs must not
            // shift a row below its neighbours in the next column.
            includeFontPadding = false
            if (Build.VERSION.SDK_INT >= 28) isFallbackLineSpacing = false
            setLineSpacing(dp(9).toFloat(), 1f)
        }
        data.columns.forEachIndexed { index, name ->
            val col = column()
            col.addView(cell(name, accent).apply {
                setPadding(dp(12), dp(12), dp(12), dp(8))
            })
            col.addView(cell(data.rows.joinToString("\n") { it[index] }, Color.WHITE).apply {
                setPadding(dp(12), 0, dp(12), dp(12))
                setTextIsSelectable(true)
            })
            grid.addView(col)
        }
        table.addView(grid)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putString("sql", editor.text.toString())
        super.onSaveInstanceState(outState)
    }

    override fun onDestroy() {
        worker.execute { session.close() }
        worker.shutdown()
        super.onDestroy()
    }
}
