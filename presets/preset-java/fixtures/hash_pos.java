import java.security.MessageDigest;

public class HashPositive {
    public byte[] hashPassword(byte[] password) throws Exception {
        MessageDigest md = MessageDigest.getInstance("MD5");
        return md.digest(password);
    }
}
