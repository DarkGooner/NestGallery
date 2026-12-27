@file:Suppress("unused", "UNUSED_PARAMETER")
package android.database.sqlite

import android.content.ContentValues
import android.content.Context
import java.io.Closeable
import java.sql.Connection
import java.sql.DriverManager
import java.sql.PreparedStatement
import java.util.Properties
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

class SQLiteStatement internal constructor(private val db: SQLiteDatabase, private val st: PreparedStatement) : Closeable {
    fun bindLong(i: Int, v: Long) = st.setLong(i, v)
    fun bindDouble(i: Int, v: Double) = st.setDouble(i, v)
    fun bindString(i: Int, v: String) = st.setString(i, v)
    fun bindBlob(i: Int, v: ByteArray) = st.setBytes(i, v)
    fun bindNull(i: Int) = st.setNull(i, java.sql.Types.NULL)
    fun clearBindings() = st.clearParameters()
    fun execute() { db.lock.withLock { st.executeUpdate() } }
    fun executeUpdateDelete(): Int = db.lock.withLock { st.executeUpdate() }
    fun executeInsert(): Long = db.lock.withLock { st.executeUpdate(); db.lastId() }
    override fun close() = st.close()
}

/** One JDBC connection behind a lock: a transaction holds the lock, so other threads wait for it to finish. */
class SQLiteDatabase internal constructor(internal val conn: Connection) {
    internal val lock = ReentrantLock()
    private var ok = false
    val isReadOnly = false

    var version: Int
        get() = rawQuery("PRAGMA user_version", null).use { it.moveToFirst(); it.getInt(0) }
        set(v) = execSQL("PRAGMA user_version = $v")

    fun enableWriteAheadLogging(): Boolean { rawQuery("PRAGMA journal_mode=WAL", null); execSQL("PRAGMA synchronous=NORMAL"); return true }

    private fun PreparedStatement.bind(args: Array<out Any?>?) { args?.forEachIndexed { i, a -> setObject(i + 1, a) } }

    fun execSQL(sql: String) = lock.withLock { conn.createStatement().use { it.execute(sql) }; Unit }
    fun execSQL(sql: String, args: Array<out Any?>) = lock.withLock { conn.prepareStatement(sql).use { it.bind(args); it.execute() }; Unit }

    fun rawQuery(sql: String, args: Array<String>?): Cursor = lock.withLock {
        conn.prepareStatement(sql).use { st ->
            st.bind(args)
            val out = ArrayList<Array<Any?>>()
            if (st.execute()) st.resultSet.use { rs ->
                val n = rs.metaData.columnCount
                while (rs.next()) out.add(Array<Any?>(n) { c -> rs.getObject(c + 1) as Any? })
            }
            Cursor(out)
        }
    }

    fun compileStatement(sql: String) = SQLiteStatement(this, conn.prepareStatement(sql))
    internal fun lastId() = rawQuery("SELECT last_insert_rowid()", null).let { it.moveToFirst(); it.getLong(0) }

    fun delete(table: String, where: String?, args: Array<String>?): Int = lock.withLock {
        conn.prepareStatement("DELETE FROM $table" + (where?.let { " WHERE $it" } ?: "")).use { it.bind(args); it.executeUpdate() }
    }

    fun insertWithOnConflict(table: String, hack: String?, cv: ContentValues, conflict: Int): Long = lock.withLock {
        val verb = if (conflict == CONFLICT_REPLACE) "INSERT OR REPLACE" else "INSERT"
        conn.prepareStatement("$verb INTO $table(${cv.map.keys.joinToString(",")}) VALUES(${cv.map.keys.joinToString(",") { "?" }})")
            .use { it.bind(cv.map.values.toTypedArray()); it.executeUpdate() }
        lastId()
    }

    fun update(table: String, cv: ContentValues, where: String?, args: Array<String>?): Int = lock.withLock {
        conn.prepareStatement("UPDATE $table SET ${cv.map.keys.joinToString(",") { "$it = ?" }}" + (where?.let { " WHERE $it" } ?: ""))
            .use { it.bind((cv.map.values.toList() + args.orEmpty().toList()).toTypedArray()); it.executeUpdate() }
    }

    fun beginTransaction() { lock.lock(); try { execSQL("BEGIN IMMEDIATE") } catch (e: Exception) { lock.unlock(); throw e }; ok = false }
    fun setTransactionSuccessful() { ok = true }
    fun endTransaction() { try { execSQL(if (ok) "COMMIT" else "ROLLBACK") } finally { lock.unlock() } }

    companion object { const val CONFLICT_REPLACE = 5 }
}

abstract class SQLiteOpenHelper(private val context: Context, private val name: String, factory: Any?, private val dbVersion: Int) {
    private val db: SQLiteDatabase by lazy {
        val file = context.getDatabasePath(name).apply { parentFile.mkdirs() }
        val d = SQLiteDatabase(DriverManager.getConnection("jdbc:sqlite:" + file.path, Properties()))
        d.execSQL("PRAGMA busy_timeout = 5000")
        onConfigure(d)
        val old = d.version
        if (old != dbVersion) {
            d.beginTransaction()
            try {
                if (old == 0) onCreate(d) else onUpgrade(d, old, dbVersion)
                d.version = dbVersion
                d.setTransactionSuccessful()
            } finally { d.endTransaction() }
        }
        onOpen(d)
        d
    }
    val readableDatabase: SQLiteDatabase get() = db
    val writableDatabase: SQLiteDatabase get() = db
    open fun onConfigure(db: SQLiteDatabase) {}
    abstract fun onCreate(db: SQLiteDatabase)
    abstract fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int)
    open fun onOpen(db: SQLiteDatabase) {}
}
