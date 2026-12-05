package io.github.kosni68.localisation

import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import io.github.kosni68.localisation.core.Fix
import io.github.kosni68.localisation.core.UploadPolicy

/**
 * Relevés en attente d'envoi, conservés sur le téléphone (base SQLite) : rien
 * n'est perdu hors réseau ou si l'application est arrêtée avant l'envoi. Un
 * relevé n'est oublié qu'une fois accepté par le tableau de bord, ou au-delà de
 * [UploadPolicy.MAX_QUEUE] relevés (les plus anciens d'abord).
 */
class PointQueue(context: Context) : SQLiteOpenHelper(context, "points.db", null, 1) {

    override fun onCreate(db: SQLiteDatabase) {
        db.execSQL(
            """CREATE TABLE points (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                recorded_at INTEGER NOT NULL,
                latitude REAL NOT NULL,
                longitude REAL NOT NULL,
                altitude REAL,
                speed REAL,
                bearing REAL,
                accuracy REAL,
                battery INTEGER
            )""",
        )
    }

    override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) = Unit

    @Synchronized
    fun add(fix: Fix) {
        val values = ContentValues().apply {
            put("recorded_at", fix.recordedAtMillis)
            put("latitude", fix.latitude)
            put("longitude", fix.longitude)
            put("altitude", fix.altitude)
            put("speed", fix.speed)
            put("bearing", fix.bearing)
            put("accuracy", fix.accuracy)
            put("battery", fix.battery)
        }
        writableDatabase.insert("points", null, values)
        writableDatabase.execSQL(
            "DELETE FROM points WHERE id <= (SELECT id FROM points ORDER BY id DESC LIMIT 1 OFFSET ?)",
            arrayOf(UploadPolicy.MAX_QUEUE),
        )
    }

    /** Relevés les plus anciens, avec leur identifiant local. */
    @Synchronized
    fun oldest(limit: Int): List<Pair<Long, Fix>> =
        readableDatabase.rawQuery(
            "SELECT id, recorded_at, latitude, longitude, altitude, speed, bearing, accuracy, battery FROM points ORDER BY id LIMIT ?",
            arrayOf(limit.toString()),
        ).use { c ->
            fun double(i: Int) = if (c.isNull(i)) null else c.getDouble(i)
            buildList {
                while (c.moveToNext()) {
                    add(
                        c.getLong(0) to Fix(
                            recordedAtMillis = c.getLong(1),
                            latitude = c.getDouble(2),
                            longitude = c.getDouble(3),
                            altitude = double(4),
                            speed = double(5),
                            bearing = double(6),
                            accuracy = double(7),
                            battery = if (c.isNull(8)) null else c.getInt(8),
                        ),
                    )
                }
            }
        }

    @Synchronized
    fun remove(ids: List<Long>) {
        if (ids.isEmpty()) return
        // Identifiants numériques lus dans la base : rien à échapper.
        writableDatabase.delete("points", "id IN (${ids.joinToString(",")})", null)
    }

    @Synchronized
    fun count(): Long =
        readableDatabase.rawQuery("SELECT count(*) FROM points", null).use { c ->
            if (c.moveToFirst()) c.getLong(0) else 0
        }
}
