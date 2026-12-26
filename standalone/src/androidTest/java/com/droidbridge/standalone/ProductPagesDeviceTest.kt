package com.droidbridge.standalone

import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.droidbridge.ui.navigation.About
import com.droidbridge.ui.navigation.Capabilities
import com.droidbridge.ui.navigation.ProductNavigation
import com.droidbridge.ui.navigation.ProductPages
import com.droidbridge.ui.navigation.rememberProductNavigation
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ProductPagesDeviceTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun anOpenPageFollowsTheStateItsCallerPassesIn() {
        var state by mutableStateOf("Starting")
        lateinit var navigation: ProductNavigation
        compose.setContent {
            val current = state
            navigation = rememberProductNavigation(Capabilities)
            ProductPages(navigation, recoveryRequired = false, primary = {}) {
                entry<Capabilities> { Text(current) }
                entry<About> { Text("about $current") }
            }
        }
        compose.onNodeWithText("Starting").assertIsDisplayed()
        compose.runOnIdle { state = "Ready" }
        compose.onNodeWithText("Ready").assertIsDisplayed()

        compose.runOnIdle { navigation.open(About) }
        compose.onNodeWithText("about Ready").assertIsDisplayed()
        compose.runOnIdle { state = "Stopped" }
        compose.onNodeWithText("about Stopped").assertIsDisplayed()
    }
}
