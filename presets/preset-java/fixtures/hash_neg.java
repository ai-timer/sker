import java.security.MessageDigest;

public class HashNegative {
    public byte[] hashPassword(byte[] password) throws Exception {
        MessageDigest md = MessageDigest.getInstance("SHA-256");
        return md.digest(password);
    }
}
