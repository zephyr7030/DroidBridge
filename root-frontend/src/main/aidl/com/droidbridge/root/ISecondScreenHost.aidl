package com.droidbridge.root;

import android.os.Bundle;

interface ISecondScreenHost {
    String call(String request) = 1;
    Bundle frame(long afterFrame) = 2;
}
