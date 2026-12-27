package com.nestgallery.viewer.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.nestgallery.viewer.BuildConfig

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AboutScreen(onBack: () -> Unit) {
    val clip = LocalClipboardManager.current
    val label = "NestGallery (${BuildConfig.BUILD_BRANCH}) ${BuildConfig.BUILD_NUMBER}"
    Scaffold(topBar = {
        TopAppBar(title = { Text("About") }, navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } })
    }) { p ->
        Column(Modifier.fillMaxSize().padding(p).padding(32.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Image(painterResource("icon.png"), null, Modifier.size(88.dp))
            Text(label, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
            val os = "${System.getProperty("os.name")} ${System.getProperty("os.version")}"
            Text("Version ${BuildConfig.VERSION_NAME} for Windows · $os · video by VLC (LGPL)", color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(BuildConfig.REPO_URL, color = MaterialTheme.colorScheme.primary)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = { runCatching { java.awt.Desktop.getDesktop().browse(java.net.URI(BuildConfig.REPO_URL)) } }) { Text("Open on GitHub") }
                OutlinedButton(onClick = { clip.setText(AnnotatedString("$label\n${BuildConfig.REPO_URL}")) }) { Text("Copy") }
            }
        }
    }
}
