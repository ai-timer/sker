import java.io.ByteArrayInputStream;
import java.io.ObjectInputStream;

public class DeserializationPositive {
    public Object parse(byte[] payload) throws Exception {
        ObjectInputStream stream = new ObjectInputStream(new ByteArrayInputStream(payload));
        return stream.readObject();
    }
}
