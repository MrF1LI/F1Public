package com.mobilehackinglab.challenge;

public final class Activity2 extends AppCompatActivity {
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        SharedPreferences preferences = getSharedPreferences("DAD4", 0);
        String stored = preferences.getString("UUU0133", null);
        if (getIntent().getAction().equals("android.intent.action.VIEW") && cd().equals(stored)) {
            byte[] keyBytes = "your_secret_key_1234567890123456".getBytes(Charsets.UTF_8);
            String expected = decrypt("AES/CBC/PKCS5Padding", "bqGrDKdQ8zo26HflRsGvVA==", new SecretKeySpec(keyBytes, "AES"));
            checkInput(expected, getIntent().getData());
        }
    }

    public final String decrypt(String algorithm, String cipherText, SecretKeySpec key) {
        Cipher cipher = Cipher.getInstance(algorithm);
        byte[] bytes = Activity2Kt.fixedIV.getBytes(Charsets.UTF_8);
        cipher.init(2, key, new IvParameterSpec(bytes));
        return new String(cipher.doFinal(Base64.decode(cipherText, 0)), Charsets.UTF_8);
    }

    private final String cd() {
        String today = new SimpleDateFormat("dd/MM/yyyy", Locale.getDefault()).format(new Date());
        Activity2Kt.cu_d = today;
        return today;
    }
}
