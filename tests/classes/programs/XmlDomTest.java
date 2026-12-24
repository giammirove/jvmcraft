import javax.xml.parsers.*;
import org.w3c.dom.*;
import java.io.*;

public class XmlDomTest {
    public static void main(String[] args) throws Exception {
        File f = new File("local/minecraft/server_classes/log4j2.xml");
        DocumentBuilderFactory factory = DocumentBuilderFactory.newInstance();
        DocumentBuilder builder = factory.newDocumentBuilder();
        Document doc = builder.parse(f);
        System.out.println("root: " + doc.getDocumentElement().getTagName());
        NodeList appenders = doc.getElementsByTagName("Console");
        System.out.println("consoles: " + appenders.getLength());
        System.out.println("OK");
    }
}
